#!/bin/sh
# Builds target/Cygnus CAD.app, with everything it needs inside.
# With --universal it builds target/universal/Cygnus CAD.app, which also runs on Intel Macs.
# That needs: rustup target add aarch64-apple-darwin x86_64-apple-darwin
set -e
cd "$(dirname "$0")"
cargo build --release -p cygnus-app -p cygnus-cli

# What the program is called. The same as NAME in crates/cygnus-app/src/about.rs.
name="Cygnus CAD"
app=target/$name.app
other=
if [ "$1" = --universal ]; then
  app=target/universal/$name.app
  other=x86_64-apple-darwin
  [ "$(uname -m)" = arm64 ] || other=aarch64-apple-darwin
  cargo build --release --target $other -p cygnus-app -p cygnus-cli
fi
version=$(./target/release/cygnus --version 2>&1 | sed 's/.*version //')
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# Copies a program into the app, for both kinds of Mac if asked to.
program() {
  if [ -n "$other" ]; then
    lipo -create "target/release/$1" "target/$other/release/$1" -output "$app/Contents/MacOS/$2"
  else
    cp "target/release/$1" "$app/Contents/MacOS/$2"
  fi
}
program cygnus-app "$name"
program cygnus cygnus-cli
strip "$app/Contents/MacOS/$name" "$app/Contents/MacOS/cygnus-cli"
cp -R fonts examples templates locale color-schemes resources/* "$app/Contents/Resources/"
cp resources/icons/cygnus.icns "$app/Contents/Resources/"
[ ! -d libraries ] || cp -R libraries "$app/Contents/Resources/"
[ ! -f COPYING ] || cp COPYING "$app/Contents/Resources/"

cat > "$app/Contents/Info.plist" <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundleDisplayName</key><string>$name</string>
  <key>CFBundleIdentifier</key><string>app.cygnuscad.CygnusCAD</string>
  <key>CFBundleExecutable</key><string>$name</string>
  <key>CFBundleIconFile</key><string>cygnus.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
  <key>CFBundleDocumentTypes</key>
  <array><dict>
    <key>CFBundleTypeName</key><string>OpenSCAD Design</string>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>org.openscad.scad</string></array>
  </dict></array>
  <key>UTImportedTypeDeclarations</key>
  <array><dict>
    <key>UTTypeIdentifier</key><string>org.openscad.scad</string>
    <key>UTTypeDescription</key><string>OpenSCAD Design</string>
    <key>UTTypeConformsTo</key><array><string>public.source-code</string></array>
    <key>UTTypeTagSpecification</key>
    <dict><key>public.filename-extension</key><array><string>scad</string></array></dict>
  </dict></array>
</dict>
</plist>
END
plutil -lint -s "$app/Contents/Info.plist"
# Without a certificate, so that it runs on this Mac.
codesign --force --sign - "$app/Contents/MacOS/cygnus-cli"
codesign --force --sign - "$app"
echo "$app"
