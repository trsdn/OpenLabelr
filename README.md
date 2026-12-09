# OpenLabelr

Etiketten für den Brother QL-700 auf dem Mac: Vorlagen, Bearbeiten und Drucken in einem
Fenster, dazu CLI, MCP-Server und Etikett-Erzeugung per KI.

## Bauen

```sh
./scripts/bundle.sh            # -> dist/OpenLabelr.app, signiert
./scripts/bundle.sh --install  # zusätzlich nach /Applications
cargo test
```

Voraussetzung: eine CUPS-Warteschlange `Brother_QL_700`. Der Brother-Treiber selbst wird nicht
benutzt (er ist nur für Intel): OpenLabelr erzeugt die Rasterbefehle und schickt sie mit
`lp -o raw` an den Drucker. Rosetta ist nicht nötig.
Die Symbolschriften alter Vorlagen werden aus dem installierten P-touch Editor und aus
`/Library/Fonts` gelesen.

## App

Oben eintippen, was aufs Etikett soll („Erdbeermarmelade, heute“). Sofort erscheinen
fertige Vorschläge aus deinen Vorlagen und eingebauten Layouts, kurz darauf die der KI.
**↑/↓** oder Klick wählt, **Enter** druckt, **⌘S** speichert. „gläser Apfelmus“ füllt die
Vorlage „Gläser“ mit „Apfelmus“.

Darunter liegt der Editor: Text ändern, Objekte ziehen, unter „Anpassen“ Schrift, Rahmen,
Bilder und Symbole. **⌘V** fügt ein Bild aus der Zwischenablage ein, mit der KI lässt sich
das Etikett auch in Worten ändern („größer“, „mit Rahmen“).

Zwei KI-Quellen ergänzen die Vorschläge: **Apple Intelligence** auf dem Mac (ohne Netz, etwa
1 s; sortiert Titel, Zusatz und Symbol, die Gestaltung macht die App) und optional ein
OpenAI-kompatibler Endpunkt (eigene Entwürfe, „Ändern lassen“). In der CLI:
`openlabelr generate "…" --apple`.

Vorlage links anklicken, tippen (der Text ist markiert), **Enter** druckt,
**Shift+Enter** macht eine neue Zeile. `{datum}` wird zum heutigen
Datum, `{inhalt}` und andere Namen werden zu Eingabefeldern. Bilder, PDFs und
`.lbx`-Dateien lassen sich ins Fenster ziehen.

## CLI

Die Programmdatei liegt in `dist/OpenLabelr.app/Contents/MacOS/openlabelr`.

```sh
openlabelr list
openlabelr print Gläser --copies 6
openlabelr print --text "Apfelmus {datum}" --media 29x90
openlabelr print --file marke.pdf              # jede Seite ein Etikett
openlabelr print --file marke.pdf --page 2     # nur Seite 2
openlabelr render Gläser --out vorschau.png
openlabelr history                             # gedruckte Etiketten, neueste zuerst
openlabelr reprint 2                           # Eintrag 2 noch einmal drucken (Standard: 1)
openlabelr import alt.lbx
openlabelr config --ai-url http://localhost:11434/v1 --ai-model <modell>
openlabelr config --ai-key-stdin        # Schlüssel landet im Schlüsselbund
openlabelr generate "Gläser-Etikett Apfelmus, heute eingekocht" --save Apfelmus
openlabelr status
```

Medien: `29x90`, `62x100`, `62x29`, `29` (Endlos), `62` (Endlos).
`OPENLABELR_DRY_RUN=datei.prn` schreibt die Rasterdaten, statt zu drucken.

Ein PDF mit mehreren Seiten (etwa Briefmarken-PDFs der Deutschen Post) wird seitenweise zu
Etiketten: jede Seite ist ein eigener Druckauftrag. Die Seiten rendert der Helfer
`openlabelr-pdf` (300 dpi, bis 200 Seiten). Ohne ihn zählt nur die erste Seite.
`render --file` nimmt die erste Seite, außer man gibt `--page` an.

Gedruckte Etiketten landen in `history.json` der Bibliothek (die letzten 50).

## MCP

```sh
claude mcp add openlabelr -- /Pfad/zu/openlabelr mcp
```

Werkzeuge: `list_templates`, `get_template`, `save_template`, `render_preview`,
`print_label` (ab 21 Stück nur mit `confirm`), `printer_status`.

Dateien nimmt der MCP-Server nur aus `<Bibliothek>/inbox` an. Weitere Ordner gibt man
beim Einrichten frei: `openlabelr mcp --allow-files ~/Downloads`. Etiketten dürfen nur
Bilder aus der Bibliothek verwenden.

## Bibliothek

`~/Documents/OpenLabelr` (umstellbar mit `openlabelr config --library <ordner>` oder
`OPENLABELR_LIBRARY`). Eine Vorlage ist eine JSON-Datei, Bilder liegen in `images/`.

## Noch offen

- Die eingelegte Rolle wird nicht erkannt; das Medium wird gewählt.
- `.lbx`-Rahmenmuster werden als einfacher Rahmen übernommen.
