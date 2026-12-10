//! German number words from dictation to digits: "sechsundzwanzig" -> "26",
//! "dritter Mai" -> "3. Mai". Only whole words that parse completely are touched.

const ARTICLES: [&str; 7] = ["ein", "eins", "eine", "einen", "einem", "einer", "eines"];
const UNITS: [(&str, u32); 10] =
    [("ein", 1), ("zwei", 2), ("zwo", 2), ("drei", 3), ("vier", 4), ("fünf", 5), ("sechs", 6), ("sieben", 7), ("acht", 8), ("neun", 9)];
const TEENS: [(&str, u32); 10] = [
    ("zehn", 10),
    ("elf", 11),
    ("zwölf", 12),
    ("dreizehn", 13),
    ("vierzehn", 14),
    ("fünfzehn", 15),
    ("sechzehn", 16),
    ("siebzehn", 17),
    ("achtzehn", 18),
    ("neunzehn", 19),
];
const TENS: [(&str, u32); 9] =
    [("zwanzig", 20), ("dreißig", 30), ("dreissig", 30), ("vierzig", 40), ("fünfzig", 50), ("sechzig", 60), ("siebzig", 70), ("achtzig", 80), ("neunzig", 90)];
const ORDINALS: [(&str, u32); 12] =
    [("erst", 1), ("zweit", 2), ("dritt", 3), ("viert", 4), ("fünft", 5), ("sechst", 6), ("siebt", 7), ("acht", 8), ("neunt", 9), ("zehnt", 10), ("elft", 11), ("zwölft", 12)];
const MONTHS: [&str; 12] = ["januar", "februar", "märz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "dezember"];

fn lookup(table: &[(&str, u32)], word: &str) -> Option<u32> {
    table.iter().find(|(w, _)| *w == word).map(|(_, v)| *v)
}

fn below_100(s: &str) -> Option<u32> {
    if let Some(v) = lookup(&TEENS, s).or_else(|| lookup(&TENS, s)).or_else(|| lookup(&UNITS, s)) {
        return Some(v);
    }
    // "sechsundzwanzig"
    UNITS.iter().find_map(|(w, v)| s.strip_prefix(w)?.strip_prefix("und").and_then(|t| lookup(&TENS, t)).map(|t| t + v))
}

/// What follows "hundert": nothing, or below 100 where a bare "eins" is fine but "ein" is not.
fn tail(s: &str) -> Option<u32> {
    match s {
        "" => Some(0),
        "ein" => None,
        "eins" => Some(1),
        s => below_100(s),
    }
}

fn tail_1000(s: &str) -> Option<u32> {
    if s.is_empty() { Some(0) } else { below_1000(s).filter(|_| s != "ein") }
}

fn below_1000(s: &str) -> Option<u32> {
    let Some((left, right)) = s.split_once("hundert") else { return below_100(s) };
    let hundreds = if left.is_empty() { 1 } else { lookup(&UNITS, left)? };
    let rest = match right.strip_prefix("und") {
        Some("") => return None,
        Some(r) => r,
        None => right,
    };
    Some(hundreds * 100 + tail(rest)?)
}

fn below_million(s: &str) -> Option<u32> {
    let Some((left, right)) = s.split_once("tausend") else { return below_1000(s) };
    let thousands = if left.is_empty() { 1 } else { below_1000(left).filter(|v| *v > 0)? };
    Some(thousands * 1000 + if right == "eins" { 1 } else { tail_1000(right)? })
}

/// Value of a number word ("zweitausendsechsundzwanzig" -> 2026). Articles ("ein", "eine", ...) are no numbers.
pub fn cardinal(word: &str) -> Option<u32> {
    let lower = word.to_lowercase();
    if lower.is_empty() || ARTICLES.contains(&lower.as_str()) {
        return None;
    }
    below_million(&lower).filter(|v| *v > 0)
}

/// Value of an ordinal word ("dritten" -> 3, "einunddreißigster" -> 31).
fn ordinal(word: &str) -> Option<u32> {
    let lower = word.to_lowercase();
    ["en", "em", "er", "es", "e"].iter().filter_map(|suffix| lower.strip_suffix(suffix)).find_map(|stem| {
        lookup(&ORDINALS, stem)
            .or_else(|| stem.strip_suffix('t').and_then(below_100).filter(|v| (13..=19).contains(v)))
            .or_else(|| stem.strip_suffix("st").and_then(below_100).filter(|v| *v >= 20 && !TEENS.iter().any(|(_, t)| t == v)))
    })
}

struct Tok<'a> {
    pre: &'a str,
    core: &'a str,
    post: &'a str,
}

fn tok(word: &str) -> Tok<'_> {
    let start = word.char_indices().find(|(_, c)| c.is_alphanumeric()).map(|(i, _)| i);
    let end = word.char_indices().rev().find(|(_, c)| c.is_alphanumeric()).map(|(i, c)| i + c.len_utf8());
    match (start, end) {
        (Some(s), Some(e)) => Tok { pre: &word[..s], core: &word[s..e], post: &word[e..] },
        _ => Tok { pre: word, core: "", post: "" },
    }
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Two tokens belong together when nothing (punctuation) sits between them.
fn joined(toks: &[Tok], i: usize) -> bool {
    toks[i].post.is_empty() && toks.get(i + 1).is_some_and(|n| n.pre.is_empty())
}

/// A whole number starting at token `i`: digits as typed, a number word, words written apart
/// ("zwei tausend", "zweihundert fünfzig") or a year ("zwanzig sechsundzwanzig").
fn value_at(toks: &[Tok], i: usize) -> Option<(String, usize)> {
    let t = &toks[i];
    if is_digits(t.core) {
        return Some((t.core.into(), 1));
    }
    if joined(toks, i) {
        let year = cardinal(t.core).filter(|a| *a == 19 || *a == 20).zip(cardinal(toks[i + 1].core).filter(|b| (10..100).contains(b)));
        if let Some((a, b)) = year {
            return Some((format!("{}", a * 100 + b), 2));
        }
    }
    for n in (2..=4usize).rev() {
        if i + n > toks.len() || !(i..i + n - 1).all(|k| joined(toks, k)) {
            continue;
        }
        let words: Vec<String> = toks[i..i + n].iter().map(|t| t.core.to_lowercase()).collect();
        let big = |w: &String| w.ends_with("hundert") || w.ends_with("tausend");
        let starts_big = |w: &String| w.starts_with("hundert") || w.starts_with("tausend");
        if !(words[..n - 1].iter().any(big) || words[1..].iter().any(starts_big)) {
            continue;
        }
        if let Some(v) = below_million(&words.concat()).filter(|v| *v > 0) {
            return Some((v.to_string(), n));
        }
    }
    cardinal(t.core).map(|v| (v.to_string(), 1))
}

fn digit_word(word: &str) -> Option<char> {
    let lower = word.to_lowercase();
    let v = match lower.as_str() {
        "null" => 0,
        "eins" => 1,
        "ein" => return None,
        w => lookup(&UNITS, w)?,
    };
    char::from_digit(v, 10)
}

/// Digits after "Komma": single digit words ("fünf null"), or one number ("fünfzig").
fn decimals(toks: &[Tok], j: usize) -> Option<(String, usize)> {
    let mut digits = String::new();
    let mut n = 0;
    while let Some(t) = toks.get(j + n) {
        if !t.pre.is_empty() || (n > 0 && !toks[j + n - 1].post.is_empty()) {
            break;
        }
        if n == 0 && is_digits(t.core) {
            return Some((t.core.into(), 1));
        }
        if let Some(d) = digit_word(t.core) {
            digits.push(d);
            n += 1;
            if n == 4 {
                break;
            }
        } else {
            if n == 0 {
                if let Some(v) = cardinal(t.core).filter(|v| (10..100).contains(v)) {
                    return Some((v.to_string(), 1));
                }
            }
            break;
        }
    }
    (!digits.is_empty()).then_some((digits, n))
}

/// A number with optional decimals ("drei Komma fünf") and "Prozent".
fn number_at(toks: &[Tok], i: usize) -> Option<(String, usize)> {
    let is = |k: usize, word: &str| toks.get(k).is_some_and(|t| t.core.eq_ignore_ascii_case(word));
    let (mut s, mut used) = match value_at(toks, i) {
        Some(found) => found,
        None if is(i, "null") && joined(toks, i) && is(i + 1, "komma") => ("0".into(), 1),
        None => return None,
    };
    if joined(toks, i + used - 1) && is(i + used, "komma") && joined(toks, i + used) {
        if let Some((digits, n)) = decimals(toks, i + used + 1) {
            s = format!("{s},{digits}");
            used += 1 + n;
        }
    }
    if joined(toks, i + used - 1) && is(i + used, "prozent") {
        s.push_str(" %");
        used += 1;
    }
    Some((s, used))
}

/// "dritter Mai" -> "3. Mai"; "dritten fünften" -> "3.5."; only when clearly a date.
fn date_at(toks: &[Tok], i: usize) -> Option<(String, usize)> {
    let t = &toks[i];
    let day = ordinal(t.core).filter(|d| (1..=31).contains(d))?;
    if !joined(toks, i) {
        return None;
    }
    let next = &toks[i + 1];
    if MONTHS.contains(&next.core.to_lowercase().as_str()) {
        return Some((format!("{}{day}.", t.pre), 1));
    }
    let month = ordinal(next.core).filter(|m| (1..=12).contains(m))?;
    let mut text = format!("{}{day}.{month}.", t.pre);
    if joined(toks, i + 1) {
        let year = value_at(toks, i + 2).filter(|(y, n)| *n <= 2 && y.parse::<u32>().is_ok_and(|y| (1900..=2100).contains(&y)));
        if let Some((year, n)) = year {
            text.push_str(&year);
            text.push_str(toks[i + 1 + n].post);
            return Some((text, 2 + n));
        }
    }
    text.push_str(toks[i + 1].post);
    Some((text, 2))
}

fn line(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let toks: Vec<Tok> = words.iter().map(|w| tok(w)).collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if let Some((text, used)) = date_at(&toks, i) {
            out.push(text);
            i += used;
        } else if let Some((number, used)) = number_at(&toks, i) {
            out.push(format!("{}{number}{}", toks[i].pre, toks[i + used - 1].post));
            i += used;
        } else {
            out.push(words[i].into());
            i += 1;
        }
    }
    out.join(" ")
}

/// Number words in `text` as digits; everything else, including capitalisation, stays.
pub fn digits(text: &str) -> String {
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cardinals_and_compounds() {
        for (word, value) in [
            ("zwei", 2),
            ("Zwölf", 12),
            ("dreizehn", 13),
            ("neunzehn", 19),
            ("zwanzig", 20),
            ("dreißig", 30),
            ("sechsundzwanzig", 26),
            ("einundzwanzig", 21),
            ("neunundneunzig", 99),
            ("einhundert", 100),
            ("hundert", 100),
            ("zweihundertfünfzig", 250),
            ("hundertzwei", 102),
            ("hunderteins", 101),
            ("tausend", 1000),
            ("zweitausendsechsundzwanzig", 2026),
            ("eintausendeins", 1001),
        ] {
            assert_eq!(cardinal(word), Some(value), "{word}");
        }
    }

    #[test]
    fn articles_and_lookalikes_are_not_numbers() {
        for word in ["ein", "eine", "einen", "einem", "einer", "eins", "Achtung", "Zweig", "Dreieck", "Elfe", "Vierkant", "Sechskant", "Neunauge", "zweiundzwanzigste", "einhundertund", "hunderteinen", ""] {
            assert_eq!(cardinal(word), None, "{word}");
        }
        for text in ["Achtung Zweig Dreieck Elfe", "Vierkant und Sechskant", "ein Apfel, eine Birne, einen Korb", "Das ist eins", "Vier-Kant", "Sechsmal"] {
            assert_eq!(digits(text), text);
        }
    }

    #[test]
    fn sentences_keep_case_and_punctuation() {
        assert_eq!(digits("Sechs Flaschen Apfelsaft"), "6 Flaschen Apfelsaft");
        assert_eq!(digits("Kiste Nummer zwölf, oben"), "Kiste Nummer 12, oben");
        assert_eq!(digits("(drei) Tassen!"), "(3) Tassen!");
        assert_eq!(digits("zwei Liter"), "2 Liter");
        assert_eq!(digits("fünfhundert Gramm Mehl"), "500 Gramm Mehl");
        assert_eq!(digits("Zeile eins\nZeile zwei"), "Zeile eins\nZeile 2");
        assert_eq!(digits("Keller  drei"), "Keller  3");
        assert_eq!(digits("{datum} sechs Stück"), "{datum} 6 Stück");
    }

    #[test]
    fn numbers_written_apart_and_years() {
        assert_eq!(digits("zwei tausend sechsundzwanzig"), "2026");
        assert_eq!(digits("zweihundert fünfzig Gramm"), "250 Gramm");
        assert_eq!(digits("einhundert zwanzig"), "120");
        assert_eq!(digits("zwanzig sechsundzwanzig"), "2026");
        assert_eq!(digits("neunzehn neunundneunzig"), "1999");
        assert_eq!(digits("zwanzig Stück"), "20 Stück");
        assert_eq!(digits("drei vier"), "3 4");
        assert_eq!(digits("zwanzig drei"), "20 3");
        assert_eq!(digits("sechs, zwanzig"), "6, 20");
    }

    #[test]
    fn decimals_and_percent() {
        assert_eq!(digits("drei Komma fünf"), "3,5");
        assert_eq!(digits("drei Komma fünf Liter"), "3,5 Liter");
        assert_eq!(digits("null Komma fünf Liter"), "0,5 Liter");
        assert_eq!(digits("zwei Komma zwei fünf Kilo"), "2,25 Kilo");
        assert_eq!(digits("zwölf Komma fünfzig"), "12,50");
        assert_eq!(digits("3 Komma 5"), "3,5");
        assert_eq!(digits("zwölf Prozent"), "12 %");
        assert_eq!(digits("Alkohol zwölf Komma fünf Prozent"), "Alkohol 12,5 %");
        assert_eq!(digits("drei Komma Mus"), "3 Komma Mus");
        assert_eq!(digits("Prozent"), "Prozent");
        assert_eq!(digits("null Fehler"), "null Fehler");
    }

    #[test]
    fn ordinals_only_in_dates() {
        assert_eq!(digits("dritter Mai"), "3. Mai");
        assert_eq!(digits("am dritten Mai"), "am 3. Mai");
        assert_eq!(digits("Erster Januar, zweiter Juni"), "1. Januar, 2. Juni");
        assert_eq!(digits("am dritten fünften"), "am 3.5.");
        assert_eq!(digits("dritter Mai zwanzig sechsundzwanzig"), "3. Mai 2026");
        assert_eq!(digits("am dritten fünften zweitausendsechsundzwanzig"), "am 3.5.2026");
        assert_eq!(digits("einunddreißigster Dezember"), "31. Dezember");
        assert_eq!(digits("zwanzigster Juli"), "20. Juli");
        assert_eq!(digits("der dritte Platz"), "der dritte Platz");
        assert_eq!(digits("Achte auf Mai"), "Achte auf Mai");
        assert_eq!(digits("erste Hilfe"), "erste Hilfe");
        assert_eq!(digits("dritter, Mai"), "dritter, Mai");
        assert_eq!(ordinal("dreizehnten"), Some(13));
        assert_eq!(ordinal("Dritte"), Some(3));
        assert_eq!(ordinal("Dreieck"), None);
    }
}
