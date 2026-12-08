#!/bin/bash
# Construit Stratège Duo.app + DMG (Intel, Apple Silicon et universel) — À LANCER SUR UN MAC.
# Prérequis : Xcode Command Line Tools (xcode-select --install) et Rust (https://rustup.rs).
set -euo pipefail
cd "$(dirname "$0")/src-tauri"
command -v cargo >/dev/null || { echo "Rust manquant : https://rustup.rs"; exit 1; }
cargo tauri --version >/dev/null 2>&1 || cargo install tauri-cli --version "^2" --locked
rustup target add aarch64-apple-darwin x86_64-apple-darwin
# DMG universel (un seul fichier pour Intel + Apple Silicon, comme Éclosia)
cargo tauri build --target universal-apple-darwin --bundles dmg,app
# DMG séparés (comme Éonis)
cargo tauri build --target aarch64-apple-darwin --bundles dmg
cargo tauri build --target x86_64-apple-darwin --bundles dmg
OUT="$(cd .. && pwd)/dmg-final"; mkdir -p "$OUT"
cp target/universal-apple-darwin/release/bundle/dmg/*.dmg "$OUT/Stratege-Duo-macOS-Universel.dmg"
cp target/aarch64-apple-darwin/release/bundle/dmg/*.dmg "$OUT/Stratege-Duo-macOS-AppleSilicon.dmg"
cp target/x86_64-apple-darwin/release/bundle/dmg/*.dmg "$OUT/Stratege-Duo-macOS-Intel.dmg"
# Signature ad hoc (obligatoire sur Apple Silicon ; pas de notarisation sans compte Apple Developer)
APP="target/universal-apple-darwin/release/bundle/macos/Stratège Duo.app"
[ -d "$APP" ] && codesign --force --deep --sign - "$APP" || true
echo "Terminé : $OUT"; ls -la "$OUT"
