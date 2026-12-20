//! Opções do OCR escolhidas pelo utilizador (GSettings, janela de Preferências).
//!
//! Estado simples, sem GTK (regra 7): a janela lê-as do GSettings e entrega-as
//! ao serviço; o motor traduz-as em argumentos do Tesseract.

/// Como o Tesseract divide a página em blocos (`--psm`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// `--psm 3`: deteção automática de colunas e blocos.
    #[default]
    Auto,
    /// `--psm 6`: um único bloco de texto uniforme (um parágrafo recortado).
    Block,
    /// `--psm 11`: texto disperso, sem ordem (capturas de ecrã, placas, interfaces).
    Sparse,
}

impl Layout {
    pub const ALL: [Layout; 3] = [Layout::Auto, Layout::Block, Layout::Sparse];

    pub fn id(self) -> &'static str {
        match self {
            Layout::Auto => "auto",
            Layout::Block => "block",
            Layout::Sparse => "sparse",
        }
    }

    /// Valor desconhecido → `Auto`.
    pub fn from_id(id: &str) -> Self {
        Self::ALL.into_iter().find(|l| l.id() == id).unwrap_or_default()
    }

    pub fn psm(self) -> &'static str {
        match self {
            Layout::Auto => "3",
            Layout::Block => "6",
            Layout::Sparse => "11",
        }
    }
}

/// Quanto trabalho o motor faz por imagem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accuracy {
    /// Uma só passagem, sem a segunda leitura das linhas sem caixas.
    Fast,
    /// Segunda passagem só se a primeira for fraca; segunda leitura no fim.
    #[default]
    Balanced,
    /// As duas passagens sempre, e a segunda leitura no fim.
    Thorough,
}

impl Accuracy {
    pub const ALL: [Accuracy; 3] = [Accuracy::Fast, Accuracy::Balanced, Accuracy::Thorough];

    pub fn id(self) -> &'static str {
        match self {
            Accuracy::Fast => "fast",
            Accuracy::Balanced => "balanced",
            Accuracy::Thorough => "thorough",
        }
    }

    /// Valor desconhecido → `Balanced`.
    pub fn from_id(id: &str) -> Self {
        Self::ALL.into_iter().find(|a| a.id() == id).unwrap_or_default()
    }
}

pub const MIN_CONFIDENCE_RANGE: std::ops::RangeInclusive<f32> = 0.2..=0.8;

#[derive(Clone, Debug, PartialEq)]
pub struct OcrOptions {
    pub engine: String,
    /// Códigos do Tesseract separados por "+", pela ordem de preferência.
    pub languages: String,
    pub layout: Layout,
    pub accuracy: Accuracy,
    /// Palavras abaixo disto são descartadas pelo motor (0.2–0.8).
    pub min_confidence: f32,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            engine: "tesseract".into(),
            languages: "por+eng".into(),
            layout: Layout::default(),
            accuracy: Accuracy::default(),
            min_confidence: super::MIN_CONFIDENCE,
        }
    }
}

impl OcrOptions {
    /// Opções vindas do GSettings (ou de outro sítio), já dentro dos limites.
    pub fn new(engine: &str, languages: &str, layout: &str, accuracy: &str, min_confidence: f64) -> Self {
        let (lo, hi) = (*MIN_CONFIDENCE_RANGE.start(), *MIN_CONFIDENCE_RANGE.end());
        let min_confidence = if min_confidence.is_finite() { (min_confidence as f32).clamp(lo, hi) } else { super::MIN_CONFIDENCE };
        Self {
            engine: engine.to_string(),
            languages: languages.to_string(),
            layout: Layout::from_id(layout),
            accuracy: Accuracy::from_id(accuracy),
            min_confidence,
        }
    }

    pub fn with_languages(languages: &str) -> Self {
        Self { languages: languages.to_string(), ..Self::default() }
    }

    /// Identifica tudo o que muda o resultado do OCR (para a chave da cache).
    pub fn cache_id(&self) -> String {
        format!(
            "{}\0{}\0{}\0{}\0{:.2}",
            self.engine,
            self.languages,
            self.layout.id(),
            self.accuracy.id(),
            self.min_confidence
        )
    }
}

/// Liga ou desliga `code` na lista "a+b+c", mantendo a ordem dos outros
/// (os novos vão para o fim). Nunca deixa a lista vazia: desligar o último
/// idioma devolve `None`.
pub fn toggle_language(languages: &str, code: &str, enabled: bool) -> Option<String> {
    let mut list: Vec<&str> = languages.split('+').filter(|l| !l.is_empty()).collect();
    if enabled {
        if !list.contains(&code) {
            list.push(code);
        }
    } else {
        list.retain(|l| *l != code);
        if list.is_empty() {
            return None;
        }
    }
    Some(list.join("+"))
}

/// Nome legível de um código de idioma do Tesseract; `None` se não o conhecermos.
pub fn language_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "afr" => "Africâner",
        "ara" => "Árabe",
        "bel" => "Bielorrusso",
        "ben" => "Bengali",
        "bul" => "Búlgaro",
        "cat" => "Catalão",
        "ces" => "Checo",
        "chi_sim" => "Chinês simplificado",
        "chi_tra" => "Chinês tradicional",
        "dan" => "Dinamarquês",
        "deu" => "Alemão",
        "ell" => "Grego",
        "eng" => "Inglês",
        "epo" => "Esperanto",
        "est" => "Estónio",
        "eus" => "Basco",
        "fas" => "Persa",
        "fin" => "Finlandês",
        "fra" => "Francês",
        "gle" => "Irlandês",
        "glg" => "Galego",
        "heb" => "Hebraico",
        "hin" => "Hindi",
        "hrv" => "Croata",
        "hun" => "Húngaro",
        "ind" => "Indonésio",
        "isl" => "Islandês",
        "ita" => "Italiano",
        "jpn" => "Japonês",
        "kor" => "Coreano",
        "lat" => "Latim",
        "lav" => "Letão",
        "lit" => "Lituano",
        "nld" => "Neerlandês",
        "nor" => "Norueguês",
        "pol" => "Polaco",
        "por" => "Português",
        "ron" => "Romeno",
        "rus" => "Russo",
        "slk" => "Eslovaco",
        "slv" => "Esloveno",
        "spa" => "Espanhol",
        "sqi" => "Albanês",
        "srp" => "Sérvio",
        "swa" => "Suaíli",
        "swe" => "Sueco",
        "tha" => "Tailandês",
        "tur" => "Turco",
        "ukr" => "Ucraniano",
        "vie" => "Vietnamita",
        _ => return None,
    })
}

/// Idiomas que o utilizador pode escolher: sem `osd` (orientação) nem `equ`
/// (equações), que não são idiomas de leitura.
pub fn selectable_languages(installed: &[String]) -> Vec<String> {
    let mut langs: Vec<String> = installed.iter().filter(|l| !matches!(l.as_str(), "osd" | "equ")).cloned().collect();
    // Pelo nome legível; os códigos desconhecidos no fim.
    langs.sort_by_key(|l| (language_name(l).is_none(), language_name(l).unwrap_or(l).to_lowercase()));
    langs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_unknown_fall_back() {
        for l in Layout::ALL {
            assert_eq!(Layout::from_id(l.id()), l);
        }
        for a in Accuracy::ALL {
            assert_eq!(Accuracy::from_id(a.id()), a);
        }
        assert_eq!(Layout::from_id("???"), Layout::Auto);
        assert_eq!(Accuracy::from_id(""), Accuracy::Balanced);
        assert_eq!(Layout::Sparse.psm(), "11");
    }

    #[test]
    fn confidence_is_clamped() {
        assert_eq!(OcrOptions::new("tesseract", "eng", "auto", "fast", 0.05).min_confidence, 0.2);
        assert_eq!(OcrOptions::new("tesseract", "eng", "auto", "fast", 0.95).min_confidence, 0.8);
        assert_eq!(OcrOptions::new("tesseract", "eng", "auto", "fast", f64::NAN).min_confidence, 0.4);
        assert_eq!(OcrOptions::new("tesseract", "eng", "auto", "fast", 0.55).min_confidence, 0.55);
    }

    #[test]
    fn every_option_changes_the_cache_id() {
        let base = OcrOptions::default();
        let variants = [
            OcrOptions { engine: "rapidocr".into(), ..base.clone() },
            OcrOptions { languages: "eng".into(), ..base.clone() },
            OcrOptions { layout: Layout::Sparse, ..base.clone() },
            OcrOptions { accuracy: Accuracy::Thorough, ..base.clone() },
            OcrOptions { min_confidence: 0.6, ..base.clone() },
        ];
        for v in &variants {
            assert_ne!(v.cache_id(), base.cache_id(), "{v:?}");
        }
        assert_eq!(base.cache_id(), OcrOptions::default().cache_id());
    }

    #[test]
    fn toggling_languages_keeps_order_and_never_empties() {
        assert_eq!(toggle_language("por+eng", "fra", true).as_deref(), Some("por+eng+fra"));
        assert_eq!(toggle_language("por+eng", "eng", true).as_deref(), Some("por+eng"));
        assert_eq!(toggle_language("por+eng+fra", "eng", false).as_deref(), Some("por+fra"));
        assert_eq!(toggle_language("por", "por", false), None);
        assert_eq!(toggle_language("", "deu", true).as_deref(), Some("deu"));
    }

    #[test]
    fn selectable_languages_hide_osd_and_sort_by_name() {
        let installed: Vec<String> = ["osd", "eng", "por", "xyz", "deu", "equ"].iter().map(|s| s.to_string()).collect();
        assert_eq!(selectable_languages(&installed), ["deu", "eng", "por", "xyz"]);
        assert_eq!(language_name("por"), Some("Português"));
        assert_eq!(language_name("xyz"), None);
    }
}
