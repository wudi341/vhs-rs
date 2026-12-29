# A short offline demo. Run from the repository root.
Output out/showcase.gif
Output out/showcase.mp4
Output out/showcase.webm
Output out/showcase.txt

Set Shell bash
Set Width 748
Set Height 406
Set FontSize 23
Set FontFamily "DejaVu Sans Mono"
Set Framerate 24
Set TypingSpeed 44ms
Set Theme "Catppuccin Mocha"
Set Margin 24
Set MarginFill "#7167ba"
Set WindowBar Colorful
Set WindowBarSize 40
Set Padding 16
Set BorderRadius 16
Set CursorBlink false
Set WaitTimeout 3s

# Define a small colored report before capture starts.
Hide
Set TypingSpeed 0ms
Type "status() {" Enter
Type "  printf '\033[1;36m╭──────────────────────────────────────────╮\033[0m\n'" Enter
Type "  printf '\033[1;36m│  \033[1;32m✓\033[0m  Native rendering                     \033[1;36m│\033[0m\n'" Enter
Type "  printf '\033[1;36m│  \033[1;32m✓\033[0m  GIF  ·  MP4  ·  WebM                 \033[1;36m│\033[0m\n'" Enter
Type "  printf '\033[1;36m╰──────────────────────────────────────────╯\033[0m\n'" Enter
Type "}" Enter
Set TypingSpeed 44ms
Wait
Ctrl+L
Show

Type "echo 'Hello, VHS!'"
Sleep 240ms
Enter
Wait
Sleep 300ms
Type "status"
Sleep 240ms
Enter
Wait
Sleep 300ms
Screenshot out/showcase.png
Sleep 1s
