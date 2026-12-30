# Changelog

Alle nennenswerten Änderungen an OpenLabelr stehen hier. Das Format folgt
[Keep a Changelog](https://keepachangelog.com/de/1.1.0/), die Versionen folgen
[Semantic Versioning](https://semver.org/lang/de/).

Zum Release wandern die Einträge unter „Unreleased“ in einen Abschnitt für die
neue Version; dessen Text wird zu den Release-Notizen.

## [Unreleased]

## [0.2.0] - 2026-12-30

Die erste veröffentlichte Version.

### Added

- **Fahne**: ein Etikett, das um einen Stab gelegt und Rücken an Rücken
  zusammengeklebt von beiden Seiten gleich lesbar ist. Auf Endlosrollen unter
  „Zuschnitt“; die Faltkante ist wählbar – nebeneinander (ein Streifen wird in
  der Mitte geteilt, der Stab steht) oder übereinander (der Stab liegt, die
  zweite Hälfte wird kopfüber gedruckt). Die Stabdicke bestimmt das freie Band
  dazwischen. Auch als `--fahne`/`--waagerecht` im CLI und `flag_mm`/`flag_fold`
  im MCP.
- **Updates**: Die App fragt einmal am Tag bei den GitHub-Releases nach einer
  neuen Version und bietet sie oben im Fenster an. Installiert wird erst auf
  Klick, und nur, wenn das Paket wie die laufende App signiert ist und
  Gatekeeper es annimmt. Abschaltbar in den Einstellungen; „Nach Updates
  suchen…“ steht im Menü.
- Die Schriftliste zeigt jeden Namen in seiner eigenen Schrift.

### Fixed

- Die beiden Helfer (PDF-Seiten, Apple Intelligence) liefen nur auf der macOS-Version, auf
  der sie gebaut wurden. Die App läuft jetzt ab macOS 14; Apple Intelligence wird ab
  macOS 26 angeboten.
- Schriften ohne normalen Schnitt – Futura, DIN Alternate, DIN Condensed, Arial
  Black, Cochin und andere – wurden in Vorschau und Druck still durch die
  Systemschrift ersetzt. Jetzt wird der nächstliegende Schnitt der gewählten
  Familie genommen.
