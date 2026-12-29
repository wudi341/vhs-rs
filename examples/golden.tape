Output out/golden.txt
Source examples/config.tape
Require stty
Env VHS_GREETING "你好，VHS"

Type "stty size" Enter Wait
Type 'echo "$VHS_GREETING"' Enter
Wait+Screen /\n你好，VHS\n/
Screenshot out/golden.png
