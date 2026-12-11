#!/bin/sh
# Builds "Printer Control Center.app" (icon + launcher) and installs it.
# Usage: macos/build-app.sh [install-dir]   (default: /Applications, or ~/Applications if not writable)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-/Applications}
[ -w "$dest" ] || dest="$HOME/Applications"
mkdir -p "$dest"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# 1. Icon: SVG -> 1024 PNG (Quick Look renders SVG) -> every size -> .icns
qlmanage -t -s 1024 -o "$work" "$here/icon.svg" >/dev/null 2>&1
png="$work/icon.svg.png"
[ -s "$png" ] || { echo "Couldn't render icon.svg" >&2; exit 1; }
set_dir="$work/AppIcon.iconset"; mkdir "$set_dir"
for s in 16 32 128 256 512; do
  sips -z $s $s "$png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2)); sips -z $d $d "$png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$work/AppIcon.icns"

# 2. The bundle: a launcher that makes sure the background service runs, then opens the page.
app="$work/Printer Control Center.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$work/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/MacOS/pcc-open" <<'SH'
#!/bin/sh
# Start the background service if it isn't running (LaunchAgent, or the binary directly), then open the page.
launchctl kickstart "gui/$(id -u)/dev.th3r.printer-control-center" >/dev/null 2>&1 \
  || { "$HOME/.cargo/bin/th3-pcc" --port 8080 >>"$HOME/Library/Logs/th3-pcc.log" 2>&1 & }
i=0; while [ $i -lt 20 ] && ! curl -s -m 1 -o /dev/null http://127.0.0.1:8080/; do sleep 0.3; i=$((i + 1)); done
open "http://localhost:8080"
SH
chmod +x "$app/Contents/MacOS/pcc-open"
cat > "$app/Contents/Info.plist" <<'PL'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Printer Control Center</string>
  <key>CFBundleDisplayName</key><string>Printer Control Center</string>
  <key>CFBundleIdentifier</key><string>dev.th3r.printer-control-center.launcher</string>
  <key>CFBundleExecutable</key><string>pcc-open</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PL
plutil -lint "$app/Contents/Info.plist" >/dev/null

rm -rf "$dest/Printer Control Center.app"
mv "$app" "$dest/"
touch "$dest/Printer Control Center.app"   # nudge Finder/Dock to pick up the icon
echo "Installed: $dest/Printer Control Center.app"
