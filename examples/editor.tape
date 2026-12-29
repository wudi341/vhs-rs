Output out/editor.gif
Output out/editor.txt
Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set FontSize 18
Set Rows 12
Set Columns 60
Set TypingSpeed 35ms
Set Padding 16
Set WindowBar Colorful
Set Margin 20
Set MarginFill "#405270"
Set BorderRadius 14
Set Theme "Dracula"
Set WaitTimeout 3s
Set Framerate 25
Set CursorBlink false
Require nano
Env LC_ALL "C"

Type "nano -I"
Enter
Wait+Screen /GNU nano/
Type 'one'
Enter
Type 'two'
Ctrl+A
Type '2. '
Up
Ctrl+A
Type '1. '
Sleep 200ms
Screenshot out/editor.png
Ctrl+X
Sleep .2s
Type 'n'
Wait
Sleep .3s
Screenshot out/returned.png
