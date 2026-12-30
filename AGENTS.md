# Hinweise für Agenten

OpenLabelr ist eine Rust-App (egui) mit zwei kleinen Swift-Helfern. `README.md` beschreibt
Bedienung, CLI, MCP und das Etikettformat.

## Bauen und prüfen

```sh
cargo test                     # alle Tests
./scripts/bundle.sh --install  # dist/OpenLabelr.app bauen, signieren, nach /Applications
```

Nach einer Installation laufen ältere `openlabelr mcp`-Prozesse noch mit dem alten Programm;
sie werden beendet und in der jeweiligen Sitzung neu verbunden.

## Regeln

- **Keine Zugangsdaten im Repository.** Der KI-Schlüssel liegt im Schlüsselbund.
- **Ein veröffentlichtes Tag wird nie verschoben.** Installierte Kopien und die Herkunftsangaben
  des Brokers beziehen sich darauf; bei einem Fehler gibt es eine neue Patch-Version.
- **Asset-Namen bleiben.** Der Updater (`src/update.rs`) sucht `OpenLabelr-v<version>-macOS-arm64.dmg`,
  sonst `OpenLabelr-<version>.dmg`, und nimmt ein Paket nur an, wenn es die Kennung
  `app.openlabelr` trägt und mit der Developer ID des Herausgebers signiert ist.
- `assets/Info.plist` ist die eine Quelle für das Bundle: `scripts/bundle.sh` und der Broker
  bauen beide daraus. Kennung, Programmname und `LSMinimumSystemVersion` stehen auch im
  Broker-Profil und ändern sich nur zusammen mit ihm.

## Releases laufen über den Broker, nie lokal

**Kein `xcrun notarytool`, kein app-spezifisches Passwort, kein Schlüsselbund-Profil dafür.**
Apple-Zugangsdaten gibt es auf diesem Rechner absichtlich nicht. Notarisiert wird über
[trsdn/macos-notarization-broker](https://github.com/trsdn/macos-notarization-broker), Profil
`openlabelr` (Adapter `openlabelr-cargo`).

1. In einem Pull Request: die Einträge unter `## [Unreleased]` in `CHANGELOG.md` unter eine
   neue Überschrift `## [X.Y.Z] - JJJJ-MM-TT` setzen und `version` in `Cargo.toml` anheben
   (`cargo check` zieht `Cargo.lock` nach).
2. Ändert sich `Cargo.lock`, braucht der Broker zuerst die neue Fassung als
   `profiles/locks/openlabelr-Cargo.lock` (eigener Pull Request dort); er baut nur, was dort
   geprüft hinterlegt ist.
3. Den gemergten Commit auf `main` als `vX.Y.Z` taggen und das Tag pushen.
4. Aus einem sauberen Checkout von `main` des Brokers: `scripts/request.sh openlabelr vX.Y.Z --publish`.
5. Das veröffentlichte Release laden, nach `/Applications` legen, starten.
