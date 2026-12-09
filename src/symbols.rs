//! Keywords for the clip art glyphs that come with P-touch Editor.
//! Only code numbers live here; the font is read from the installed app.

pub const FONT: &str = "PTC Dingbats2";

/// (glyph code, German keywords; the first one is its name)
pub const SYMBOLS: &[(u32, &str)] = &[
    // food
    (61696, "ananas"), (61698, "apfel äpfel apfelmus cider"), (61699, "banane"), (61700, "traube wein trauben"),
    (61702, "pfirsich"), (61704, "melone"), (61705, "nuss nüsse walnuss haselnuss"), (61706, "kirsche"),
    (61709, "erdbeer"), (61710, "birne"), (61711, "zitrone orange limette zitrus"), (61714, "eier"),
    (61715, "kartoffel"), (61716, "karotte möhre"), (61717, "tomate"), (61718, "knoblauch zwiebel"),
    (61719, "pilz champignon"), (61721, "brokkoli gemüse"), (61723, "kürbis"), (61726, "kuchen torte"),
    (61727, "sahne"), (61728, "eis"), (61729, "fisch"), (61732, "bonbon süßigkeit süßes"),
    // kitchen
    (61952, "besteck essen"), (61953, "wasserkocher"), (61954, "glas gläser trinkglas"), (61955, "pfanne"),
    (61956, "salz gewürz"), (61957, "pfeffer mühle"), (61960, "backofen braten"), (61971, "kaffee"),
    (61972, "toast brot"), (61976, "löffel"), (61980, "topf suppe eintopf"), (61985, "backen teig mehl"),
    (61987, "tee kanne"),
    // home and health
    (58368, "zahnbürste"), (58372, "flasche flüssig öl essig sirup likör saft"), (58375, "küchenrolle papier"),
    (58379, "friseur schere"), (58387, "tablette medikament kapsel"), (58388, "medizin arznei apotheke"),
    (58390, "verbandskasten erste-hilfe"), (58391, "reiniger spray putzmittel klarspüler"),
    (58393, "seife waschen"), (58396, "batterie"), (58397, "akku"), (58400, "pflaster"),
    (58402, "chemie labor säure"), (58405, "zahn"), (58406, "ventilator lüfter"), (58407, "lampe glühbirne leuchtmittel"),
    // seasons and events
    (59394, "fasching karneval"), (59400, "ostern küken"), (59402, "osterei"), (59404, "glück klee"),
    (59405, "regen schirm"), (59410, "camping zelt"), (59413, "silvester feuerwerk"), (59418, "halloween"),
    (59426, "party feier"), (59427, "weihnacht advent glocke"), (59429, "kranz"),
    (59649, "geburtstag"), (59654, "sekt anstoßen hochzeit"), (59663, "geschenk"), (59667, "rose"),
    // garage and garden
    (62720, "farbe streichen maler"), (62721, "eimer lack"), (62722, "pinsel"), (62725, "feuerlöscher"),
    (62728, "hammer werkzeug"), (62729, "schraubendreher schraubenzieher"), (62730, "säge"), (62731, "schlüssel maulschlüssel"),
    (62733, "schraube nagel dübel"), (62736, "mutter muttern"), (62737, "zange"), (62738, "bohrer bohrmaschine akkuschrauber"),
    (62740, "werkzeugkiste werkstatt"), (62741, "klebeband tape"),
    (60162, "sonnenblume samen saatgut"), (60168, "baum holz"), (60175, "tulpe blume zwiebeln"), (60188, "pflanze setzling kräuter"),
    (60189, "kaktus"), (60182, "blatt laub"),
    // office
    (60928, "schlüsselbund"), (60929, "maus"), (60930, "laptop computer rechner"), (60931, "drucker toner"),
    (60936, "telefon"), (60938, "tastatur"), (60945, "kalender termin"), (60947, "liste notiz"),
    (60948, "papiere unterlagen"), (60949, "ordner akten dokumente"), (60953, "schrank ablage archiv"),
    (60956, "brief post adresse"), (60961, "schloss privat"), (60962, "schlüssel"), (60965, "wlan wifi internet netzwerk"),
    // clothes
    (57859, "shirt t-shirt"), (57864, "pullover"), (57867, "hose jeans"), (57886, "jacke"), (57856, "unterwäsche wäsche"),
    // signs
    (62464, "achtung warnung vorsicht"), (62465, "strom elektrik sicherung hochspannung"), (62466, "info hinweis"),
    (62468, "verboten stopp"), (62482, "rauchen"), (62483, "feuer brennbar"), (62485, "notausgang fluchtweg"),
    (62492, "müll abfall"),
];

/// Short words must match exactly, longer ones also inside compounds.
fn matches(word: &str, keyword: &str) -> bool {
    if keyword.chars().count() < 4 {
        word == keyword
    } else {
        word.contains(keyword)
    }
}

/// Codes of the symbols that fit the words of `text`, best first.
pub fn find(text: &str) -> Vec<u32> {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '-').filter(|w| !w.is_empty()).collect();
    let mut hits: Vec<(usize, u32)> = Vec::new();
    for (code, keywords) in SYMBOLS {
        // The longest matching keyword wins: "erdbeer" beats "eis".
        let best = keywords.split(' ').filter(|k| words.iter().any(|w| matches(w, k))).map(str::len).max();
        if let Some(len) = best {
            hits.push((len, *code));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.into_iter().map(|(_, code)| code).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compounds_match_and_short_words_do_not() {
        assert_eq!(find("Erdbeermarmelade")[0], 61709);
        assert!(find("Weihnachtsdeko Dachboden").contains(&59427));
        // "eis" must not fire inside "Preis"
        assert!(find("Preis").is_empty());
        assert!(find("xyz").is_empty());
    }
}
