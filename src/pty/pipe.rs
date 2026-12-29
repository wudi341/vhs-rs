//! ConPTY exposes blocking pipes. Keep the output pipe drained separately
//! and bound the number of buffers retained for a fast producer.
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use portable_pty::MasterPty;

pub(super) struct Stream {
    writer: Box<dyn Write + Send>,
    output: Receiver<io::Result<Vec<u8>>>,
    buffer: Vec<u8>,
}

impl Stream {
    pub fn new(master: &dyn MasterPty) -> Result<Self> {
        let mut reader = master.try_clone_reader()?;
        let writer = master.take_writer()?;
        let (tx, output) = mpsc::sync_channel(32);
        thread::Builder::new().spawn(move || {
            let mut buffer = [0; 32768];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(Ok(buffer[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                }
            }
        })?;
        Ok(Self {
            writer,
            output,
            buffer: Vec::new(),
        })
    }

    pub fn pending(&self) -> bool {
        false
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()?;
        Ok(())
    }

    pub fn read(&mut self, timeout: Duration) -> Result<Option<&[u8]>> {
        match self.output.recv_timeout(timeout) {
            Ok(result) => {
                self.buffer = result?;
                Ok(Some(&self.buffer))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Ok(Some(&[])),
        }
    }
}
