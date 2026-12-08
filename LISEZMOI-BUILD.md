# Construire les DMG natifs (Mac ou GitHub Actions)
Sur un Mac : `xcode-select --install`, installer Rust (rustup), puis `./build_mac.sh` → `dmg-final/` (Universel, AppleSilicon, Intel).
Sans Mac : copier ce dossier dans un dépôt GitHub et lancer le workflow « build-mac » à la main (onglet Actions).
Les DMG ne sont pas notarisés : premier lancement par clic droit > Ouvrir.
Vérifié ici : `cargo check` sous Windows. Non testé : build macOS, lancement, PepperFlash, Trousseau.
