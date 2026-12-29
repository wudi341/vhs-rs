# The last two repaints in a Bubble Tea spinners recording, then the first
# phase again. Wait for a key between paints so a slow host cannot skip one.
set -eu
stty raw -echo
printf '\033[?25l\033[2J\033[6;1H'
for phase in '∙●∙' '∙∙●' '∙●∙'; do
    printf '\033[4A\n \033[38;5;69m%s\033[0m \033[38;5;252mSpinning...\033[0m\033[K\r\n\n\n\033[75D' "$phase"
    IFS= read -r -n 1 -t 10 key
done
