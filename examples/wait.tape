# Match the output line so the echoed command cannot satisfy Wait.
Output out/wait.gif
Output out/wait.txt
Set Width 640
Set Height 240
Set Padding 24
Set CursorBlink false
Set TypingSpeed 40ms
Set Theme "Catppuccin Mocha"

Type "echo Ready. 42 items"
Enter
Wait+Screen@5s /(?m)^\QReady. \E\d+ items$/
Screenshot out/wait.png
Sleep 800ms
