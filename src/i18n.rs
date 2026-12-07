pub fn label<'a>(lang: &str, en: &'a str, fr: &'a str) -> &'a str {
    if lang == "fr" {
        fr
    } else {
        en
    }
}
