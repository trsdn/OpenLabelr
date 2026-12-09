// Sorts a typed line into label fields with Apple's on-device model.
// stdin: {"input": "...", "symbols": ["apfel", ...]}   stdout: {"title","detail","symbol"}
// Design stays in the app; the small model only has to understand the text.
import Foundation
import FoundationModels

struct Request: Decodable { let input: String; let symbols: [String] }

/// Filled from the request before the schema below is first used.
nonisolated(unsafe) var symbolChoices: [String] = ["keins"]

@Generable struct Draft {
    @Guide(description: "Hauptzeile: wovon das Etikett handelt, nur Wörter aus der Eingabe") var title: String
    @Guide(description: "Alle übrigen Angaben aus der Eingabe, sonst leer") var detail: String
    @Guide(description: "Symbol, das den Gegenstand zeigt, sonst keins", .anyOf(symbolChoices)) var symbol: String
}

let instructions = """
Du teilst die Eingabe für ein Etikett auf. title ist der Gegenstand, detail enthält alle übrigen Angaben wörtlich. Nichts erfinden. Das Wort heute wird zu {datum}. Wörter wie Etikett, Schild oder Warnschild beschreiben nur die Art und gehören nicht aufs Etikett.
Beispiele:
Eingabe: Apfelmus, gestern gekocht
title: Apfelmus | detail: gestern gekocht | symbol: apfel
Eingabe: Schild für den Keller: Licht ausmachen
title: Licht ausmachen | detail: Keller | symbol: lampe
Eingabe: Ordner Steuer 2025
title: Steuer 2025 | detail: | symbol: ordner
"""

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

@main struct Helper {
    static func main() async {
        guard case .available = SystemLanguageModel.default.availability else {
            fail("Apple Intelligence ist nicht verfügbar (in den Systemeinstellungen einschalten)")
        }
        guard let request = try? JSONDecoder().decode(Request.self, from: FileHandle.standardInput.readDataToEndOfFile()) else {
            fail("ungültige Anfrage")
        }
        symbolChoices += request.symbols
        do {
            let draft = try await LanguageModelSession(instructions: instructions).respond(
                to: "Eingabe: " + request.input, generating: Draft.self, options: GenerationOptions(temperature: 0.1)
            ).content
            let reply = ["title": draft.title, "detail": draft.detail, "symbol": draft.symbol]
            FileHandle.standardOutput.write(try JSONEncoder().encode(reply))
        } catch {
            fail(error.localizedDescription)
        }
    }
}
