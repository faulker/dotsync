# Sourced (hidden) by demo.tape. Builds a throwaway dotsync home with demo configs
# and a `dotsync` shell function that uses it, showing that home as `~` in output.
DEMO_ROOT=$(mktemp -d)
BIN="$PWD/target/debug/dotsync"
dotsync() { "$BIN" --root "$DEMO_ROOT" "$@" 2>&1 | sed "s#$DEMO_ROOT#~#g"; }
dotsync target add folder drive "$DEMO_ROOT/Google Drive/dotsync" >/dev/null
sed -i '' 's/^machine_name = .*/machine_name = "studio"/' "$DEMO_ROOT/Library/Application Support/dotsync/config.toml"
cp templates/{zed,ghostty}.toml "$DEMO_ROOT/Library/Application Support/dotsync/store/_templates/"
mkdir -p "$DEMO_ROOT/.config/zed"
echo '{ "theme": "One Dark", "buffer_font_size": 15 }' > "$DEMO_ROOT/.config/zed/settings.json"
dotsync approve zed "$(dotsync review zed | grep -o 'approve zed [0-9a-f]*' | awk '{print $3}')" >/dev/null
