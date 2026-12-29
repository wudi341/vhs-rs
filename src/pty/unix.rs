//! A PTY is duplex. A child may stop reading until its next repaint is
//! drained, so neither large pastes nor automatic replies can block us.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use nix::errno::Errno;
use nix::fcntl::{FcntlArg, OFlag, fcntl};
use nix::poll::{PollFd, PollFlags};
use portable_pty::MasterPty;

pub(super) struct Stream {
    fd: File,
    buffer: Box<[u8]>,
    pending: VecDeque<u8>,
}

impl Stream {
    pub fn new(master: &dyn MasterPty) -> Result<Self> {
        let raw = master.as_raw_fd().context("missing PTY descriptor")?;
        // SAFETY: the master owns the descriptor for the duration of this
        // borrow. Only the independently owned duplicate escapes this call.
        let fd = File::from(unsafe { BorrowedFd::borrow_raw(raw) }.try_clone_to_owned()?);
        let flags = OFlag::from_bits_retain(fcntl(&fd, FcntlArg::F_GETFL)?);
        fcntl(&fd, FcntlArg::F_SETFL(flags | OFlag::O_NONBLOCK))?;
        Ok(Self {
            fd,
            buffer: vec![0; 32768].into_boxed_slice(),
            pending: VecDeque::new(),
        })
    }

    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn try_write(fd: &mut File, bytes: &[u8]) -> io::Result<usize> {
        match fd.write(bytes) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(0)
            }
            result => result,
        }
    }

    pub fn write(&mut self, mut bytes: &[u8]) -> Result<()> {
        if !self.pending() {
            let n = Self::try_write(&mut self.fd, bytes)?;
            bytes = &bytes[n..];
        }
        // Only undelivered bytes count. Never silently lose part of a key.
        ensure!(
            self.pending.len() + bytes.len() <= 1024 * 1024,
            "terminal input buffer full"
        );
        self.pending.extend(bytes);
        Ok(())
    }

    pub fn read(&mut self, timeout: Duration) -> Result<Option<&[u8]>> {
        let mut events = PollFlags::POLLIN;
        if self.pending() {
            events |= PollFlags::POLLOUT;
        }
        let mut fds = [PollFd::new(self.fd.as_fd(), events)];
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
        let ready = nix::poll::ppoll(&mut fds, Some(timeout.into()), None);
        #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
        let ready = nix::poll::poll(&mut fds, nix::poll::PollTimeout::try_from(timeout)?);
        match ready {
            Ok(0) | Err(Errno::EINTR) => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        let ready = fds[0].revents().context("unknown PTY poll flags")?;
        if ready.contains(PollFlags::POLLOUT) {
            let n = Self::try_write(&mut self.fd, self.pending.as_slices().0)?;
            self.pending.drain(..n);
            if ready == PollFlags::POLLOUT {
                return Ok(None);
            }
        }
        match self.fd.read(&mut self.buffer) {
            Ok(n) => Ok(Some(&self.buffer[..n])),
            // Linux reports EIO after the last slave closes.
            Err(e) if e.raw_os_error() == Some(nix::libc::EIO) => Ok(Some(&[])),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
}
