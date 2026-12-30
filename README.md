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

Im Bereich „Anpassen“ legt **+ Code** einen QR-Code an (Inhalt, Art: QR-Code / Code 128 / EAN-13; Fehler stehen rot unter dem Feld). Enthält die getippte Zeile eine Web-Adresse (`http`, `https`, `www.`), schlägt die App „Mit QR-Code“ vor.

Bei einem Text erscheint unter „Anpassen“ **Feld einfügen** (Datum, Datum + 30 Tage, Uhrzeit, Laufende Nummer, Jahr,
Kalenderwoche); enthält das Etikett `{nr}`, steht neben „Anzahl“ der Block „Nummerierung“ (Start, Schritt, Stellen).
Beim Diktieren werden „morgen“ und „in 3 Tagen/Wochen“ im Zusatz zu `{datum+1}` bzw. `{datum+3}`/`{datum+14}`.

Bei einem Bild bietet „Anpassen“ **Darstellung** (Automatisch / Strichzeichnung / Foto) und **Invertieren**; unter „Anpassen“ stellen „Nach vorn“ und „Nach hinten“ die Stapelreihenfolge ein.

Vorlage links anklicken, tippen (der Text ist markiert), **Enter** druckt (nach dem Countdown),
**Shift+Enter** macht eine neue Zeile. `{datum}` wird zum heutigen
Datum, `{inhalt}` und andere Namen werden zu Eingabefeldern.

## CLI

Die Programmdatei liegt in `dist/OpenLabelr.app/Contents/MacOS/openlabelr`.

```sh
openlabelr list
openlabelr print Gläser --copies 6
openlabelr print --text "Apfelmus {datum}" --media 29x90
openlabelr print Gläser --copies 6 --cut end   # Schnitt erst nach dem letzten Etikett
openlabelr print --text "Kiste {nr}" --copies 10 --start 21   # Kiste 21 … Kiste 30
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

Platzhalter, die das Programm selbst füllt: `{datum}` (heute, TT.MM.JJJJ), `{datum+30}` / `{datum-7}`
(heute plus/minus Tage), `{zeit}` (HH:MM), `{jahr}`, `{monat}` (zweistellig), `{kw}` (ISO-Kalenderwoche)
und `{nr}`, die laufende Nummer: Jede gedruckte Kopie bekommt die nächste Nummer (`start`, `start + step`, …;
Vorschau: die erste). Alle anderen Namen werden Eingabefelder. Mit `--start N` (CLI, MCP: `start`) beginnt die
Zählung bei N statt beim `start` des Etiketts. Im Serienmodus der App (jede Zeile ein Etikett) zählt `{nr}` über
alle gedruckten Etiketten weiter: erste Zeile = Nummern `start …`, zweite Zeile setzt danach fort. Nach einem
erfolgreichen Druck in der App rückt `start` auf die nächste freie Nummer vor. `reprint` druckt dieselben Nummern
noch einmal (der Verlauf speichert `start`).

Schneiden: Standard ist ein Schnitt nach jedem Etikett (`--cut each`). `--cut end` (MCP: `cut: "end"`, App: Auswahl
neben „Anzahl“ ab 2 Stück) schneidet erst nach dem letzten Etikett des Auftrags: Der Druckauftrag sendet dann
`ESC i A n` mit n = Anzahl der Etiketten im Auftrag (höchstens 255) statt 1; Auto-Schnitt und Schnitt am Ende
bleiben an. Das ließ sich nur am Befehlscode prüfen, nicht an einem echten Druck (und ob der QL-700 `ESC i A`
beachtet, ist nicht belegt). Der Verlauf merkt sich die Einstellung für `reprint`.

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
Ursprung oben links, so wie das Etikett gelesen wird. Auf Endlosrollen ist `portrait` ein
**Streifen** (Text quer über die Rolle, Standard), `landscape` ein **Band** (Text längs der Rolle);
`length` (nur Endlos, Punkt) ist die Höhe des Streifens bzw. Länge des Bandes, ohne `length` richtet sie
sich nach dem Inhalt (mindestens 12,7 mm). Gestanzt ist `landscape` quer, `portrait` hochkant.
Ein Streifen mit einer Zeile ist 15 mm hoch und verbraucht dazu 3 mm Vorlauf an jedem Ende. CLI:
`--text … --media 62 --hoehe 25` (Streifen 25 mm hoch), `--band` (Band), `--hoch` (gestanzt hochkant);
MCP: `orientation` und `height_mm` neben `text`.

**Fahne** (nur Endlos): `flag` ist die Dicke eines Stabs in Punkt. Das Etikett wird dann zweimal
gedruckt, dazwischen bleibt Band für einmal um den Stab frei; um den Stab gelegt und Rücken an Rücken
zusammengeklebt ist es von beiden Seiten gleich lesbar. `objects` beschreiben eine Hälfte. `fold`
wählt die Faltkante: `vertical` (Standard) stellt die Hälften nebeneinander (Stab steht), `horizontal`
übereinander, die zweite kopfüber (Stab liegt). Folgen die Hälften längs der Rolle aufeinander, wird
das Etikett doppelt so lang; teilen sie sich die Breite der Rolle (Streifen nebeneinander), ist jede
halb so breit und es braucht kein Band mehr. In der App: „Fahne“ unter Zuschnitt; CLI: `--fahne [MM]`
(ohne Zahl 6 mm) und `--waagerecht`; MCP: `flag_mm` und `flag_fold`, mit jeder Quelle.

Jedes Objekt hat `type`, `x`, `y`, `w`, `h` (optional `rotation`, im
Uhrzeigersinn) und je nach Typ:

| `type` | Eigenschaften (Standard) |
| --- | --- |
| `text` | `text`, `font` ("Helvetica"), `bold`, `italic`, `size`, `auto_fit` (true), `align` (`left`/`center`/`right`), `invert` (false: weiße Schrift auf schwarzem Kasten, Ecken 3 pt), `underline` (false), `valign` (`top`/`middle`/`bottom`, Standard `middle`: der Textblock sitzt mittig im Kasten), `line_spacing` (1.0, 0.7–2.0; Faktor auf die Zeilenhöhe), `spacing` (0 pt, -1 bis 10; Abstand zwischen den Buchstaben); alles gilt auch mit `auto_fit` |
| `rect` | `stroke` (1.5, 0.5–8 pt), `radius` (0), `style` (`solid`/`dashed`/`dotted`/`double`, Standard `solid`), `fill` (false; true = schwarze Fläche), `shape` (`rect` Standard oder `ellipse`; die Ellipse füllt den Kasten, ignoriert `radius`, Kreis = `w` gleich `h`; `solid` und `double` sind exakt, `dashed` und `dotted` gleichmäßig um den Umfang verteilt) |
| `line` | `stroke` (1.5, 0.5–8 pt), `style` wie bei `rect`; gerade Linie mittig im Kasten, waagerecht wenn `w >= h`, sonst senkrecht |
| `code` | `data` (Platzhalter erlaubt), `symbology` (`qr` Standard, `code128`, `ean13`); Module sind ganze Druckpunkte (300 dpi), so groß wie der Kasten erlaubt, mittig; Ruhezone im Kasten (QR 4 Module rundum, Strichcodes 10 Module links und rechts); Strichcodes füllen die Kastenhöhe, kein Klartext (dafür ein eigenes `text`). EAN-13: 12 oder 13 Ziffern, Prüfziffer wird ergänzt bzw. geprüft; Code 128: druckbares ASCII; QR: höchstens 500 Byte. Passt der Code nicht (kleiner als 1 Punkt je Modul), meldet das Etikett „Code passt nicht in den Kasten“ |
| `symbol` | `font`, `code` |
| `image` | `file` (aus `images/`), `mode` (`auto` Standard: Strichzeichnungen hart geschwellt, Fotos gerastert; `line` immer hart, `photo` immer gerastert), `invert` (false; Schwarz und Weiß vertauscht). Die KI kann keine Bilder anlegen; vorhandene Bilder bleiben bei „Ändern lassen“ mit allen Einstellungen unverändert |

`double` ist dreimal so dick wie `stroke` (zwei Linien mit einer Linienstärke Abstand).
Auf Etikettebene gibt es `numbering` für `{nr}`: `{"start":1,"step":1,"digits":0}` (`digits` = Nullen
vorne, 0–12; `step` nicht 0). Fehlt es, gilt `start` 1, `step` 1, ohne Nullen.
Die Reihenfolge in `objects` ist die Stapelreihenfolge: spätere Objekte liegen über früheren (in der App:
„Nach vorn“ / „Nach hinten“ unter „Anpassen“).
Fehlende Eigenschaften nehmen den Standardwert, ältere Vorlagen laden unverändert; die neuen
Eigenschaften werden nur gespeichert, wenn sie vom Standard abweichen.

## Updates

Die App fragt einmal am Tag bei den [Releases](https://github.com/trsdn/OpenLabelr/releases)
nach einer neuen Version und bietet sie oben im Fenster an; „Nach Updates suchen…“ im Menü
fragt sofort. Installiert wird erst auf Klick: Das Paket wird geladen, seine Signatur mit der
der laufenden App verglichen (gleiche Developer ID, gleiche Kennung) und von Gatekeeper
geprüft, dann wird die App ersetzt und neu gestartet. Vorlagen, Verlauf und Einstellungen
bleiben, sie liegen nicht in der App. Eine selbst gebaute Kopie (ad hoc signiert) ersetzt
sich nicht selbst und verweist auf die Release-Seite. Abschalten: Einstellungen › Updates.

## Noch offen

- Die eingelegte Rolle wird nicht erkannt; das Medium wird gewählt.
- `.lbx`-Rahmenmuster werden als einfacher Rahmen übernommen (gestrichelte Linie bleibt gestrichelt); einfache Rechtecke ohne Füllung und gerade Linien werden übernommen, gefüllte Formen nicht.

## Lizenz

[MIT](LICENSE). Brother, QL-700 und P-touch sind Marken der Brother Industries, Ltd.;
OpenLabelr ist ein unabhängiges Projekt und steht in keiner Verbindung zu Brother.
