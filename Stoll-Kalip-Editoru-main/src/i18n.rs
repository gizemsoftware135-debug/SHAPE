use std::sync::atomic::{AtomicU8, Ordering};

/// User-selected UI language preference stored in `%APPDATA%\kalipeditor\settings.ini`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LangPreference {
    /// Detect from Windows UI language (`Turkish` -> TR, all other locales -> EN).
    #[default]
    Auto,
    /// Force Turkish UI.
    Tr,
    /// Force English UI.
    En,
}

impl LangPreference {
    pub fn from_ini(val: &str) -> Self {
        match val.trim().to_ascii_lowercase().as_str() {
            "tr" | "turkish" | "türkçe" | "turkce" => Self::Tr,
            "en" | "english" | "ingilizce" => Self::En,
            _ => Self::Auto,
        }
    }

    pub fn to_ini(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tr => "tr",
            Self::En => "en",
        }
    }

    pub fn resolve(self) -> ActiveLang {
        match self {
            Self::Auto => detect_system_lang(),
            Self::Tr => ActiveLang::Tr,
            Self::En => ActiveLang::En,
        }
    }
}

/// Resolved runtime UI language (`Tr` = 0, `En` = 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ActiveLang {
    Tr = 0,
    En = 1,
}

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(ActiveLang::Tr as u8);

/// Detect active UI language from the OS locale (`0x1F` = Turkish -> TR, otherwise EN).
pub fn detect_system_lang() -> ActiveLang {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        let primary = lang_id & 0x03FF;
        if primary == 0x1F {
            ActiveLang::Tr
        } else {
            ActiveLang::En
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        ActiveLang::Tr
    }
}

/// Apply a `LangPreference` globally so all UI panels and dialogs immediately switch language.
pub fn set_language_preference(pref: LangPreference) {
    set_active_lang(pref.resolve());
}

/// Set the resolved `ActiveLang` directly (useful for instant switching and unit tests).
pub fn set_active_lang(lang: ActiveLang) {
    ACTIVE_LANG.store(lang as u8, Ordering::Relaxed);
}

/// Return the currently active UI language.
#[inline]
pub fn active_lang() -> ActiveLang {
    if ACTIVE_LANG.load(Ordering::Relaxed) == ActiveLang::En as u8 {
        ActiveLang::En
    } else {
        ActiveLang::Tr
    }
}

/// Returns `true` when English UI is active.
#[inline]
pub fn is_en() -> bool {
    ACTIVE_LANG.load(Ordering::Relaxed) == ActiveLang::En as u8
}

/// Return `en` when English UI is active, otherwise `tr`.
#[inline]
pub fn tr_en(tr: &'static str, en: &'static str) -> &'static str {
    if is_en() {
        en
    } else {
        tr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_preference_ini_roundtrip_and_tr_en_switch() {
        assert_eq!(LangPreference::from_ini("auto"), LangPreference::Auto);
        assert_eq!(LangPreference::from_ini("tr"), LangPreference::Tr);
        assert_eq!(LangPreference::from_ini("en"), LangPreference::En);
        assert_eq!(LangPreference::Auto.to_ini(), "auto");
        assert_eq!(LangPreference::Tr.to_ini(), "tr");
        assert_eq!(LangPreference::En.to_ini(), "en");

        let prev = active_lang();
        set_active_lang(ActiveLang::Tr);
        assert!(!is_en());
        assert_eq!(tr_en("Dosya", "File"), "Dosya");

        set_active_lang(ActiveLang::En);
        assert!(is_en());
        assert_eq!(tr_en("Dosya", "File"), "File");

        set_active_lang(prev);
    }
}
