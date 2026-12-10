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
**Pfeil hoch/runter** oder Klick wählt einen Vorschlag (in Leserichtung; links/rechts bewegen
den Textcursor). „gläser Apfelmus“ füllt die Vorlage „Gläser“ mit „Apfelmus“. Ein „x6“ am
Ende der Eingabe heißt sechs Stück (auch „mal 6“, „sechs mal“, „sechsmal“); nach dem Druck
verschwindet es aus der Zeile. Diktierte Zahlen werden zu Ziffern („sechs Flaschen“ → „6 Flaschen“,
„dritter Mai“ → „3. Mai“, „drei Komma fünf“ → „3,5“).

**Enter** druckt nicht sofort: oben läuft ein Countdown von 2 s („Druckt in 2 s …“). **Esc**
oder „Abbrechen“ stoppt ihn, ein zweites Enter druckt gleich, und wird das Etikett währenddessen
geändert, entfällt der Druck. Gedruckt wird im Hintergrund („Druckt …“), das Fenster bleibt
bedienbar; weitere Druckwünsche werden bis zum Ende ignoriert.

Links wechselt man zwischen **Vorlagen** (zweispaltiges Bilderraster mit Suche, Name darunter)
und **Verlauf**: die zuletzt gedruckten Etiketten (die letzten 50) mit Zeit und Stückzahl. Ein
Klick lädt eines in den Editor (als unbenanntes Etikett), „Nochmal“ druckt es erneut, ebenfalls
mit Countdown.

Darunter liegt der Editor: Text ändern, Objekte ziehen, unter „Anpassen“ Schrift, Rahmen,
Bilder und Symbole. Unter der Vorschau steht die bedruckbare Größe in mm.

Editor: Ein Klick wählt ein Objekt (Rahmen nur am Rand), ein Klick ins Leere hebt die Auswahl
auf. Gezogen wird das Objekt, an den vier Eckgriffen ändert man die Größe (die Gegenecke bleibt).
Dabei rasten Kanten und Mitte an Etikettrand, Etikettmitte und anderen Objekten ein (rosa
Hilfslinie); **⌘** oder **Alt** gedrückt halten schaltet das ab. X, Y, B, H, Linie und Ecken
stehen unter „Anpassen“ in mm, dort auch „Waagerecht mittig“ und „Senkrecht mittig“. Hat die
Vorschau den Fokus (Klick darauf, blauer Rand): **Pfeile** schieben um 0,5 mm (mit **Shift**
5 mm), **Entf** löscht das Objekt (das letzte bleibt), **⌘D** dupliziert, **Tab** wählt das
nächste. In Textfeldern gelten diese Tasten nicht. **⌘Z** macht Änderungen am Etikett rückgängig,
**⇧⌘Z** stellt sie wieder her (bis zu 100 Schritte; ein Ziehen oder eine Tipp-Folge ohne Pause
ist ein Schritt). In der Eingabezeile oben, der Suche und den Einstellungen gilt das Rückgängig
des jeweiligen Feldes. **⌘V** fügt ein Bild aus der Zwischenablage ein, mit der KI lässt sich
das Etikett auch in Worten ändern („größer“, „mit Rahmen“).

Bilder, PDFs und `.lbx`-Dateien lassen sich ins Fenster ziehen, über „Importieren…“ öffnen oder
(Dateien) mit ⌘V einfügen. Hat ein PDF mehrere Seiten (etwa Briefmarken), wird jede Seite ein
Etikett: unter der Vorschau blättert man mit „<“ und „>“ („Seite 2 von 5“). **Drucken druckt alle
Seiten**, jede in der eingestellten Stückzahl; mit „nur diese Seite“ nur die angezeigte. Wird
etwas anderes geladen, verschwinden die Seiten. Ein PDF mit einer Seite verhält sich wie ein Bild.

Tastenkürzel: **⌘N** neues Etikett (Cursor in die Eingabezeile), **⌘P** drucken (wie Enter),
**⌘S** als Vorlage speichern, **⌘F** Vorlagen durchsuchen, **⌘1** / **⌘2** Vorlagen / Verlauf.
Das Fenster folgt dem hellen oder dunklen Erscheinungsbild von macOS.

Zwei KI-Quellen ergänzen die Vorschläge: **Apple Intelligence** auf dem Mac (ohne Netz, etwa
1 s; sortiert Titel, Zusatz und Symbol, die Gestaltung macht die App) und optional ein
OpenAI-kompatibler Endpunkt (eigene Entwürfe, „Ändern lassen“). In der CLI:
`openlabelr generate "…" --apple`.

Vorlage links anklicken, tippen (der Text ist markiert), **Enter** druckt (nach dem Countdown),
**Shift+Enter** macht eine neue Zeile. `{datum}` wird zum heutigen
Datum, `{inhalt}` und andere Namen werden zu Eingabefeldern.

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

### Etikettformat

`{"media":"29x90","orientation":"landscape","objects":[…]}`; alle Maße in Punkt (1/72 Zoll),
Ursprung oben links. Jedes Objekt hat `type`, `x`, `y`, `w`, `h` (optional `rotation`, im
Uhrzeigersinn) und je nach Typ:

| `type` | Eigenschaften (Standard) |
| --- | --- |
| `text` | `text`, `font` ("Helvetica"), `bold`, `italic`, `size`, `auto_fit` (true), `align` (`left`/`center`/`right`), `invert` (false: weiße Schrift auf schwarzem Kasten, Ecken 3 pt), `underline` (false) |
| `rect` | `stroke` (1.5, 0.5–8 pt), `radius` (0), `style` (`solid`/`dashed`/`dotted`/`double`, Standard `solid`), `fill` (false; true = schwarze Fläche) |
| `line` | `stroke` (1.5, 0.5–8 pt), `style` wie bei `rect`; gerade Linie mittig im Kasten, waagerecht wenn `w >= h`, sonst senkrecht |
| `symbol` | `font`, `code` |
| `image` | `file` (aus `images/`) |

`double` ist dreimal so dick wie `stroke` (zwei Linien mit einer Linienstärke Abstand).
Fehlende Eigenschaften nehmen den Standardwert, ältere Vorlagen laden unverändert; die neuen
Eigenschaften werden nur gespeichert, wenn sie vom Standard abweichen.

## Noch offen

- Die eingelegte Rolle wird nicht erkannt; das Medium wird gewählt.
- `.lbx`-Rahmenmuster werden als einfacher Rahmen übernommen (gestrichelte Linie bleibt gestrichelt); einfache Rechtecke ohne Füllung und gerade Linien werden übernommen, gefüllte Formen nicht.
