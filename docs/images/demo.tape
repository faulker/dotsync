# Re-record from the project root: cargo build -p dotsync-cli && vhs docs/images/demo.tape
# Runs against a throwaway home (docs/images/demo-setup.sh), never your real configs.
Output docs/images/demo.gif
Set Shell "bash"
Set FontSize 15
Set Width 1200
Set Height 430
Set Padding 24
Set Theme "Catppuccin Mocha"
Set TypingSpeed 45ms

Hide
Type "source docs/images/demo-setup.sh && PS1='$ ' && clear" Enter
Sleep 1s
Show

Type "dotsync status" Sleep 400ms Enter
Sleep 3s
Type "dotsync setup zed" Sleep 400ms Enter
Sleep 1.5s
Type "dotsync sync" Sleep 400ms Enter
Sleep 1.5s
Type "dotsync profile zed work --local" Sleep 400ms Enter
Sleep 2s
Type "dotsync profile zed" Sleep 400ms Enter
Sleep 3s
