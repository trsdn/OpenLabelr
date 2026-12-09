# OpenLabelr – Design

Stand: 2026-12-09 · Status: freigegeben ("leg los", 2026-12-09); Rust statt Swift

## Absicht

Der Brother P-touch Editor trennt Formatvorlagen, Etiketten und Drucken und ist für
„schnell ein Etikett machen“ viel zu umständlich. OpenLabelr ist eine eigene, bessere
Mac-App für den Brother QL-700 – kein Nachbau der Brother-Oberfläche. Maßstab: wie
schnell kommt man vom Gedanken zum gedruckten Etikett.

## Ziele

1. Vorlagen, Bearbeiten und Drucken in **einem Fenster**.
2. Vorlage anklicken, Text ändern, Enter – gedruckt.
3. Etikett per KI erzeugen lassen, über einen frei einstellbaren **OpenAI-kompatiblen Endpunkt**.
4. Von außen steuerbar: **CLI** und **MCP-Server**, wie bei den Craft-Apps.
5. Vorhandene `.lbx`-Vorlagen weiterverwenden (Import).

## Nicht-Ziele (erste Version)

- Andere Drucker als der QL-700, Bluetooth, WLAN
- `.lbx` schreiben (nur lesen)
- Datenbankanbindung, Adressbuch, Barcode-/QR-Objekte (kommen in den vorhandenen Dateien nicht vor)
- Schnellleiste per globalem Tastenkürzel (kann später aufgesetzt werden)
- Eigener USB-Treiber

**Gescheitert wäre es,** wenn für ein einfaches Textetikett wieder mehrere Fenster oder
Dialoge nötig sind, oder wenn der Ausdruck anders aussieht als die Vorschau.

## Rahmenbedingungen

- QL-700 per USB, in CUPS als `Brother_QL_700` mit Brother-Treiber eingerichtet; 300 dpi
- Rust, wie die Craft-Apps: `eframe/egui` (Oberfläche), `tiny-skia` + `cosmic-text` (Rendern), `ureq` (KI); macOS
- Genutzte Medien: 29 × 90 mm (überwiegend), 29 mm und 62 mm Endlos, 62 × 100 mm
- Nicht bedruckbarer Rand laut PPD: ca. 1,5 mm seitlich, 3 mm an den Enden
- 20 vorhandene `.lbx`-Dateien (ZIP mit `label.xml`): Text, Bild, ClipArt, Rahmen, Symbol

## Ansätze

| | Idee | Dafür | Dagegen |
|---|---|---|---|
| **A (gewählt)** | Ein Fenster: Vorlagen links, Etikett Mitte, Eigenschaften rechts | schnell und gestaltbar | mehr Oberfläche zu bauen |
| B | Schnellleiste per Tastenkürzel | am schnellsten für Wiederholungen | nicht zum Gestalten |
| C | Formular mit Feldern je Vorlage | sehr einfach | freies Gestalten umständlich |

## Aufbau

Ein Kern, drei Zugänge – so können App, CLI und KI nie auseinanderlaufen.

```
              ┌───────────── LabelKit ─────────────┐
App (egui)    │ Modell · Bibliothek · Renderer     │
CLI           │ Druck (CUPS) · lbx-Import · KI     │
MCP (stdio)   └────────────────────────────────────┘
```

- **Modell:** Etikett = Medium, Ausrichtung, Liste von Objekten (Text, Bild, Rahmen,
  Symbol) mit Position in Punkt. Gespeichert als lesbares JSON, Bilder liegen daneben.
- **Bibliothek:** ein Ordner, Voreinstellung `~/Documents/OpenLabelr`, umstellbar (z. B.
  auf SynologyDrive). Eine Vorlage ist einfach ein gespeichertes Etikett.
- **Renderer:** *ein* Zeichencode für Vorschau, PNG-Export und Druck.
- **Druck:** über die vorhandene CUPS-Warteschlange; Medium, Anzahl, Schnitt als Optionen.

## Oberfläche

```
┌─────────────┬──────────────────────────┬─────────────┐
│ 🔍 Suchen   │ [✨ Beschreib dein Etikett…          ] │
│ ▸ Gläser    │  ┌────────────────────┐  │ Medium      │
│   Cider     │  │      Apfelmus      │  │ Schrift     │
│   Weihnacht │  │      Dez 2026      │  │ Größe: auto │
│   + Neu     │  └────────────────────┘  │ Anzahl  [6] │
│             │   29 × 90 mm             │ [Drucken ⏎] │
└─────────────┴──────────────────────────┴─────────────┘
```

- Direkt ins Etikett tippen; Enter druckt, ⇧Enter neue Zeile, ⌘S speichert als Vorlage.
- Schriftgröße passt sich automatisch an (abschaltbar).
- Platzhalter `{datum}` und frei benannte wie `{inhalt}`.
- Serie: mehrere Zeilen einfügen → je Zeile ein Etikett.
- Bild oder PDF (z. B. Internetmarke) hineinziehen und drucken.

## KI-Erzeugung

- Einstellungen: Basis-URL, Modellname, API-Schlüssel (Schlüssel im Schlüsselbund).
  Funktioniert mit jedem `/v1/chat/completions`, auch lokal.
- Eingabe in Worten („Gläser-Etikett Apfelmus, heute eingekocht“). Das Modell liefert
  Etikett-JSON im eigenen Format; die App prüft es, zeigt die Vorschau.
- Die KI-Funktion der App **druckt nie selbst**.
- Ungültige Antwort: ein Wiederholversuch mit der Fehlermeldung, dann Fehler anzeigen.

## CLI

```
openlabelr list
openlabelr print <vorlage> [--set inhalt=Apfelmus] [--copies 6]
openlabelr print --text "Apfelmus" --media 29x90
openlabelr print --file marke.png --media 29x90
openlabelr render <vorlage> --out vorschau.png
openlabelr new <name> --json-file etikett.json
openlabelr config …
openlabelr generate "<Beschreibung>" [--save name]
openlabelr import <datei.lbx …>
openlabelr status
openlabelr mcp
```

`--json` liefert maschinenlesbare Ausgabe; Fehler gehen mit Exit-Code ≠ 0 nach stderr.

## MCP

`openlabelr mcp` (stdio) bietet: `list_templates`, `get_template`, `save_template`,
`render_preview` (liefert PNG, damit die KI ihr Ergebnis sehen kann), `print_label`,
`printer_status`.

Vorschlag zum Schutz vor Etikettenverschwendung: `print_label` druckt bis 20 Stück direkt,
darüber nur mit ausdrücklichem `confirm: true`.

Dateizugriff über MCP: nur `<Bibliothek>/inbox` und beim Start freigegebene Ordner;
Etiketten verweisen ausschließlich auf Bilder der Bibliothek.

## Fehlerfälle

- Drucker aus oder nicht erreichbar: klare Meldung, kein stilles Einreihen in die Warteschlange.
- Gewähltes Medium passt nicht zur eingelegten Rolle: warnen, wenn die Rolle erkennbar ist.
- `.lbx` mit nicht unterstütztem Element: importieren, was geht, und das Fehlende benennen.
- Fehlende Schrift (in alten Dateien z. B. „Helsinki“): Ersatzschrift und Hinweis.

## Offen, zuerst zu erproben

- **Rollenerkennung:** Lässt sich der Status des QL-700 neben dem Brother-Treiber über USB
  abfragen? Wenn nein, bleibt das Medium eine Auswahl in der App.
- **Endlosrolle mit variabler Länge:** `Custom.BxH` im Brother-Treiber prüfen.
- Testdrucke verbrauchen Etiketten; vorher ankündigen.

## Zweite Ausbaustufe: Inhalt tippen, App gestaltet (freigegeben 2026-12-09)

Das Erstellen war in der ersten Version nicht besser als im P-touch Editor. Deshalb:
Eingabezeile oben, darunter Vorschlagskacheln (passende Vorlagen, eingebaute Layouts mit
Symbol, nach 0,9 s Tipp-Pause drei KI-Entwürfe, abschaltbar), darunter der bisherige
Editor. Bilder per ⌘V. Ändern in Worten. Eigenschaften hinter „Anpassen“.

## Abweichungen der ersten Version

- Getippt wird im Textfeld unter der Vorschau, nicht im Etikett selbst.
- Keine Rollenerkennung.
- Druck nicht über den Brother-Treiber (nur Intel, ohne Rosetta nicht lauffähig), sondern mit
  eigenen Rasterbefehlen über `lp -o raw`.

## Prüfung

Unit-Tests für Modell, Auto-Größe, Platzhalter, `.lbx`-Import (mit den echten Dateien als
Vorlage, aber Testdaten im Repo ohne private Inhalte) und Renderer (Bildvergleich).
Abnahme: echter Ausdruck auf 29 × 90 mm entspricht der Vorschau.

## Dem Umsetzer überlassen

Projektstruktur, MCP-Protokoll selbst oder per Bibliothek, genaues JSON-Schema,
Symbolauswahl (SF Symbols als Ersatz für Brother-ClipArt, wo sinnvoll).
