//! Internationalization module supporting 5 languages with zero external dependencies.

use std::path::Path;

/// Supported languages
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Pl,
    De,
    Es,
    Fr,
}

impl Lang {
    /// ISO 639-1 language code (e.g., "en", "pl", "de", "es", "fr")
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Pl => "pl",
            Lang::De => "de",
            Lang::Es => "es",
            Lang::Fr => "fr",
        }
    }

    /// Language badge for display (e.g., "EN", "PL")
    pub fn badge(self) -> &'static str {
        match self {
            Lang::En => "EN",
            Lang::Pl => "PL",
            Lang::De => "DE",
            Lang::Es => "ES",
            Lang::Fr => "FR",
        }
    }

    /// Cycle to next language
    pub fn next(self) -> Self {
        match self {
            Lang::En => Lang::Pl,
            Lang::Pl => Lang::De,
            Lang::De => Lang::Es,
            Lang::Es => Lang::Fr,
            Lang::Fr => Lang::En,
        }
    }

    /// Parse language from various formats
    pub fn parse_loose(input: &str) -> Option<Self> {
        let lower = input.to_lowercase();
        let lower = lower.trim();

        // Strip encoding suffix (e.g., "pl_PL.UTF-8" → "pl_pl")
        let lower = if let Some(dot_idx) = lower.find('.') {
            &lower[..dot_idx]
        } else {
            lower
        };

        // Replace common separators with underscore for normalization
        let normalized = lower.replace('-', "_");

        // Extract language code from "xx" or "xx_XX" or "xx-XX"
        let code = if normalized.len() >= 2 {
            &normalized[..2]
        } else {
            normalized.as_str()
        };

        match code {
            "en" => Some(Lang::En),
            "pl" => Some(Lang::Pl),
            "de" => Some(Lang::De),
            "es" => Some(Lang::Es),
            "fr" => Some(Lang::Fr),
            _ => None,
        }
    }
}

/// Text key for all UI strings
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextKey {
    // HUD pills
    HudOrbit,
    HudFlip,
    HudGrid,
    HudFocus,
    HudNewPanel,
    HudNewTab,
    HudHelp,
    HudSettings,

    // Settings panel
    SettingsTitle,
    SettingsCloseHint,
    SettingsPreset,
    SettingsFontFamily,
    SettingsFontSize,
    SettingsLineHeight,
    SettingsGlassDensity,
    SettingsWindowOpacity,
    SettingsFresnel,
    SettingsGlow,
    SettingsReflection,
    SettingsBorderBrightness,
    SettingsReducedMotion,
    SettingsReducedTransparency,
    SettingsSaveCustom,
    SettingsExportTheme,
    SettingsImportTheme,
    SettingsResetPreset,
    SettingsSystemMonospace,
    SettingsOn,
    SettingsOff,

    // Context menu items
    MenuCopy,
    MenuPaste,
    MenuSearch,
    MenuNewTab,
    MenuNewPanel,
    MenuToggleFocus,
    MenuCloseTab,

    // Help modal
    HelpTitle,
    HelpCloseHint,

    // Search bar
    SearchPrompt,
    SearchHints,
    SearchNoMatches,

    // Toasts
    ToastCopied,
    ToastPasted,
    ToastNothingSelected,
    ToastClipboardUnavailable,
    ToastAutoPanelOn,
    ToastAutoPanelOff,
    ToastFontPrefix,
    ToastGlassPrefix,
    ToastLanguagePrefix,
    ToastUrlOpened,
    ToastFocusOn,
    ToastFocusOff,
    ToastThemeSaved,
    ToastThemeExported,
    ToastThemeImported,
    ToastThemeImportFailed,
    ToastPresetReset,
    ToastThemePrefix,
}

/// Translate a text key to the given language
pub fn tr(lang: Lang, key: TextKey) -> &'static str {
    match (lang, key) {
        (Lang::En, TextKey::HudOrbit) => "Orbit",
        (Lang::En, TextKey::HudFlip) => "Flip",
        (Lang::En, TextKey::HudGrid) => "Grid",
        (Lang::En, TextKey::HudFocus) => "Focus",
        (Lang::En, TextKey::HudNewPanel) => "New Panel",
        (Lang::En, TextKey::HudNewTab) => "New Tab",
        (Lang::En, TextKey::HudHelp) => "Help",
        (Lang::En, TextKey::HudSettings) => "Settings",
        (Lang::En, TextKey::SettingsTitle) => "PRISM Settings - Personal Glass Profile",
        (Lang::En, TextKey::SettingsCloseHint) => "Press ESC or click outside to close",
        (Lang::En, TextKey::SettingsPreset) => "Preset",
        (Lang::En, TextKey::SettingsFontFamily) => "Font Family",
        (Lang::En, TextKey::SettingsFontSize) => "Font Size",
        (Lang::En, TextKey::SettingsLineHeight) => "Line Height",
        (Lang::En, TextKey::SettingsGlassDensity) => "Glass Density",
        (Lang::En, TextKey::SettingsWindowOpacity) => "Window Opacity",
        (Lang::En, TextKey::SettingsFresnel) => "Fresnel Rim",
        (Lang::En, TextKey::SettingsGlow) => "Edge Glow",
        (Lang::En, TextKey::SettingsReflection) => "Reflection",
        (Lang::En, TextKey::SettingsBorderBrightness) => "Border Brightness",
        (Lang::En, TextKey::SettingsReducedMotion) => "Reduced Motion",
        (Lang::En, TextKey::SettingsReducedTransparency) => "Reduced Transparency",
        (Lang::En, TextKey::SettingsSaveCustom) => "Save Custom",
        (Lang::En, TextKey::SettingsExportTheme) => "Export",
        (Lang::En, TextKey::SettingsImportTheme) => "Import",
        (Lang::En, TextKey::SettingsResetPreset) => "Reset",
        (Lang::En, TextKey::SettingsSystemMonospace) => "System Monospace",
        (Lang::En, TextKey::SettingsOn) => "ON",
        (Lang::En, TextKey::SettingsOff) => "OFF",
        (Lang::En, TextKey::MenuCopy) => "Copy",
        (Lang::En, TextKey::MenuPaste) => "Paste",
        (Lang::En, TextKey::MenuSearch) => "Search",
        (Lang::En, TextKey::MenuNewTab) => "New Tab",
        (Lang::En, TextKey::MenuNewPanel) => "New Panel",
        (Lang::En, TextKey::MenuToggleFocus) => "Toggle Focus",
        (Lang::En, TextKey::MenuCloseTab) => "Close Tab",
        (Lang::En, TextKey::HelpTitle) => "PRISM Terminal - Shortcuts",
        (Lang::En, TextKey::HelpCloseHint) => "Press ESC or click to close",
        (Lang::En, TextKey::SearchPrompt) => "Search: ",
        (Lang::En, TextKey::SearchHints) => "Type to search, Esc to close, Enter to jump",
        (Lang::En, TextKey::SearchNoMatches) => "No matches found",
        (Lang::En, TextKey::ToastCopied) => "Copied to clipboard",
        (Lang::En, TextKey::ToastPasted) => "Pasted",
        (Lang::En, TextKey::ToastNothingSelected) => "Nothing selected",
        (Lang::En, TextKey::ToastClipboardUnavailable) => "Clipboard unavailable",
        (Lang::En, TextKey::ToastAutoPanelOn) => "Auto-panel: ON",
        (Lang::En, TextKey::ToastAutoPanelOff) => "Auto-panel: OFF",
        (Lang::En, TextKey::ToastFontPrefix) => "Font: ",
        (Lang::En, TextKey::ToastGlassPrefix) => "Glass: ",
        (Lang::En, TextKey::ToastLanguagePrefix) => "Language: ",
        (Lang::En, TextKey::ToastUrlOpened) => "URL opened",
        (Lang::En, TextKey::ToastFocusOn) => "Focus mode: ON",
        (Lang::En, TextKey::ToastFocusOff) => "Focus mode: OFF",
        (Lang::En, TextKey::ToastThemeSaved) => "Custom theme saved",
        (Lang::En, TextKey::ToastThemeExported) => "Theme exported",
        (Lang::En, TextKey::ToastThemeImported) => "Theme imported",
        (Lang::En, TextKey::ToastThemeImportFailed) => "Theme import failed",
        (Lang::En, TextKey::ToastPresetReset) => "Preset reset to defaults",
        (Lang::En, TextKey::ToastThemePrefix) => "Theme: ",

        (Lang::Pl, TextKey::HudOrbit) => "Orbita",
        (Lang::Pl, TextKey::HudFlip) => "Obrót",
        (Lang::Pl, TextKey::HudGrid) => "Siatka",
        (Lang::Pl, TextKey::HudFocus) => "Skupienie",
        (Lang::Pl, TextKey::HudNewPanel) => "Nowy Panel",
        (Lang::Pl, TextKey::HudNewTab) => "Nowa Karta",
        (Lang::Pl, TextKey::HudHelp) => "Pomoc",
        (Lang::Pl, TextKey::HudSettings) => "Opcje",
        (Lang::Pl, TextKey::SettingsTitle) => "Ustawienia PRISM - Osobisty Profil Szkła",
        (Lang::Pl, TextKey::SettingsCloseHint) => "Naciśnij ESC lub kliknij poza oknem",
        (Lang::Pl, TextKey::SettingsPreset) => "Motyw",
        (Lang::Pl, TextKey::SettingsFontFamily) => "Czcionka",
        (Lang::Pl, TextKey::SettingsFontSize) => "Rozmiar czcionki",
        (Lang::Pl, TextKey::SettingsLineHeight) => "Wysokość linii",
        (Lang::Pl, TextKey::SettingsGlassDensity) => "Gęstość szkła",
        (Lang::Pl, TextKey::SettingsWindowOpacity) => "Krycie okna",
        (Lang::Pl, TextKey::SettingsFresnel) => "Krawędź Fresnela",
        (Lang::Pl, TextKey::SettingsGlow) => "Poświata krawędzi",
        (Lang::Pl, TextKey::SettingsReflection) => "Odbicie",
        (Lang::Pl, TextKey::SettingsBorderBrightness) => "Jasność ramki",
        (Lang::Pl, TextKey::SettingsReducedMotion) => "Ograniczony ruch",
        (Lang::Pl, TextKey::SettingsReducedTransparency) => "Mniejsza przezroczystość",
        (Lang::Pl, TextKey::SettingsSaveCustom) => "Zapisz własny",
        (Lang::Pl, TextKey::SettingsExportTheme) => "Eksportuj",
        (Lang::Pl, TextKey::SettingsImportTheme) => "Importuj",
        (Lang::Pl, TextKey::SettingsResetPreset) => "Resetuj",
        (Lang::Pl, TextKey::SettingsSystemMonospace) => "Systemowa stała",
        (Lang::Pl, TextKey::SettingsOn) => "WŁ",
        (Lang::Pl, TextKey::SettingsOff) => "WYŁ",
        (Lang::Pl, TextKey::MenuCopy) => "Kopiuj",
        (Lang::Pl, TextKey::MenuPaste) => "Wklej",
        (Lang::Pl, TextKey::MenuSearch) => "Szukaj",
        (Lang::Pl, TextKey::MenuNewTab) => "Nowa Karta",
        (Lang::Pl, TextKey::MenuNewPanel) => "Nowy Panel",
        (Lang::Pl, TextKey::MenuToggleFocus) => "Przełącz Skupienie",
        (Lang::Pl, TextKey::MenuCloseTab) => "Zamknij Kartę",
        (Lang::Pl, TextKey::HelpTitle) => "PRISM Terminal - Skróty",
        (Lang::Pl, TextKey::HelpCloseHint) => "Naciśnij ESC lub kliknij aby zamknąć",
        (Lang::Pl, TextKey::SearchPrompt) => "Szukaj: ",
        (Lang::Pl, TextKey::SearchHints) => "Wpisz aby szukać, Esc aby zamknąć, Enter aby przejść",
        (Lang::Pl, TextKey::SearchNoMatches) => "Brak wyników",
        (Lang::Pl, TextKey::ToastCopied) => "Skopiowano do schowka",
        (Lang::Pl, TextKey::ToastPasted) => "Wklejono",
        (Lang::Pl, TextKey::ToastNothingSelected) => "Nic nie zaznaczono",
        (Lang::Pl, TextKey::ToastClipboardUnavailable) => "Schowek niedostępny",
        (Lang::Pl, TextKey::ToastAutoPanelOn) => "Auto-panel: WŁ.",
        (Lang::Pl, TextKey::ToastAutoPanelOff) => "Auto-panel: WYŁ.",
        (Lang::Pl, TextKey::ToastFontPrefix) => "Czcionka: ",
        (Lang::Pl, TextKey::ToastGlassPrefix) => "Szkło: ",
        (Lang::Pl, TextKey::ToastLanguagePrefix) => "Język: ",
        (Lang::Pl, TextKey::ToastUrlOpened) => "Adres URL otwarty",
        (Lang::Pl, TextKey::ToastFocusOn) => "Tryb skupienia: WŁ.",
        (Lang::Pl, TextKey::ToastFocusOff) => "Tryb skupienia: WYŁ.",
        (Lang::Pl, TextKey::ToastThemeSaved) => "Zapisano własny motyw",
        (Lang::Pl, TextKey::ToastThemeExported) => "Motyw wyeksportowany",
        (Lang::Pl, TextKey::ToastThemeImported) => "Motyw zaimportowany",
        (Lang::Pl, TextKey::ToastThemeImportFailed) => "Błąd importu motywu",
        (Lang::Pl, TextKey::ToastPresetReset) => "Przywrócono domyślny motyw",
        (Lang::Pl, TextKey::ToastThemePrefix) => "Motyw: ",

        (Lang::De, TextKey::HudOrbit) => "Umlaufbahn",
        (Lang::De, TextKey::HudFlip) => "Flip",
        (Lang::De, TextKey::HudGrid) => "Gitter",
        (Lang::De, TextKey::HudFocus) => "Fokus",
        (Lang::De, TextKey::HudNewPanel) => "Neues Panel",
        (Lang::De, TextKey::HudNewTab) => "Neuer Tab",
        (Lang::De, TextKey::HudHelp) => "Hilfe",
        (Lang::De, TextKey::HudSettings) => "Opt.",
        (Lang::De, TextKey::SettingsTitle) => "PRISM Einstellungen - Glasprofil",
        (Lang::De, TextKey::SettingsCloseHint) => "ESC drücken oder außerhalb klicken",
        (Lang::De, TextKey::SettingsPreset) => "Vorlage",
        (Lang::De, TextKey::SettingsFontFamily) => "Schriftart",
        (Lang::De, TextKey::SettingsFontSize) => "Schriftgröße",
        (Lang::De, TextKey::SettingsLineHeight) => "Zeilenhöhe",
        (Lang::De, TextKey::SettingsGlassDensity) => "Glasdichte",
        (Lang::De, TextKey::SettingsWindowOpacity) => "Fensterdeckkraft",
        (Lang::De, TextKey::SettingsFresnel) => "Fresnel-Kante",
        (Lang::De, TextKey::SettingsGlow) => "Kantenglühen",
        (Lang::De, TextKey::SettingsReflection) => "Reflexion",
        (Lang::De, TextKey::SettingsBorderBrightness) => "Rahmenhelligkeit",
        (Lang::De, TextKey::SettingsReducedMotion) => "Reduzierte Bewegung",
        (Lang::De, TextKey::SettingsReducedTransparency) => "Reduzierte Transparenz",
        (Lang::De, TextKey::SettingsSaveCustom) => "Speichern",
        (Lang::De, TextKey::SettingsExportTheme) => "Exportieren",
        (Lang::De, TextKey::SettingsImportTheme) => "Importieren",
        (Lang::De, TextKey::SettingsResetPreset) => "Zurücksetzen",
        (Lang::De, TextKey::SettingsSystemMonospace) => "System-Monospace",
        (Lang::De, TextKey::SettingsOn) => "AN",
        (Lang::De, TextKey::SettingsOff) => "AUS",
        (Lang::De, TextKey::MenuCopy) => "Kopieren",
        (Lang::De, TextKey::MenuPaste) => "Einfügen",
        (Lang::De, TextKey::MenuSearch) => "Suchen",
        (Lang::De, TextKey::MenuNewTab) => "Neuer Tab",
        (Lang::De, TextKey::MenuNewPanel) => "Neues Panel",
        (Lang::De, TextKey::MenuToggleFocus) => "Fokus umschalten",
        (Lang::De, TextKey::MenuCloseTab) => "Tab schließen",
        (Lang::De, TextKey::HelpTitle) => "PRISM Terminal - Tastenkombinationen",
        (Lang::De, TextKey::HelpCloseHint) => "ESC drücken oder klicken zum Schließen",
        (Lang::De, TextKey::SearchPrompt) => "Suche: ",
        (Lang::De, TextKey::SearchHints) => {
            "Zum Suchen eingeben, ESC zum Schließen, Eingabe zum Springen"
        }
        (Lang::De, TextKey::SearchNoMatches) => "Keine Ergebnisse gefunden",
        (Lang::De, TextKey::ToastCopied) => "In Zwischenablage kopiert",
        (Lang::De, TextKey::ToastPasted) => "Eingefügt",
        (Lang::De, TextKey::ToastNothingSelected) => "Nichts ausgewählt",
        (Lang::De, TextKey::ToastClipboardUnavailable) => "Zwischenablage nicht verfügbar",
        (Lang::De, TextKey::ToastAutoPanelOn) => "Auto-Panel: AN",
        (Lang::De, TextKey::ToastAutoPanelOff) => "Auto-Panel: AUS",
        (Lang::De, TextKey::ToastFontPrefix) => "Schriftart: ",
        (Lang::De, TextKey::ToastGlassPrefix) => "Glas: ",
        (Lang::De, TextKey::ToastLanguagePrefix) => "Sprache: ",
        (Lang::De, TextKey::ToastUrlOpened) => "URL geöffnet",
        (Lang::De, TextKey::ToastFocusOn) => "Fokusmodus: AN",
        (Lang::De, TextKey::ToastFocusOff) => "Fokusmodus: AUS",
        (Lang::De, TextKey::ToastThemeSaved) => "Eigenes Theme gespeichert",
        (Lang::De, TextKey::ToastThemeExported) => "Theme exportiert",
        (Lang::De, TextKey::ToastThemeImported) => "Theme importiert",
        (Lang::De, TextKey::ToastThemeImportFailed) => "Theme-Import fehlgeschlagen",
        (Lang::De, TextKey::ToastPresetReset) => "Vorlage zurückgesetzt",
        (Lang::De, TextKey::ToastThemePrefix) => "Theme: ",

        (Lang::Es, TextKey::HudOrbit) => "Órbita",
        (Lang::Es, TextKey::HudFlip) => "Girar",
        (Lang::Es, TextKey::HudGrid) => "Cuadrícula",
        (Lang::Es, TextKey::HudFocus) => "Enfoque",
        (Lang::Es, TextKey::HudNewPanel) => "Nuevo Panel",
        (Lang::Es, TextKey::HudNewTab) => "Nueva Pestaña",
        (Lang::Es, TextKey::HudHelp) => "Ayuda",
        (Lang::Es, TextKey::HudSettings) => "Ajustes",
        (Lang::Es, TextKey::SettingsTitle) => "Ajustes de PRISM - Perfil de Cristal",
        (Lang::Es, TextKey::SettingsCloseHint) => "Presiona ESC o haz clic fuera para cerrar",
        (Lang::Es, TextKey::SettingsPreset) => "Tema",
        (Lang::Es, TextKey::SettingsFontFamily) => "Fuente",
        (Lang::Es, TextKey::SettingsFontSize) => "Tamaño de fuente",
        (Lang::Es, TextKey::SettingsLineHeight) => "Altura de línea",
        (Lang::Es, TextKey::SettingsGlassDensity) => "Densidad de cristal",
        (Lang::Es, TextKey::SettingsWindowOpacity) => "Opacidad de ventana",
        (Lang::Es, TextKey::SettingsFresnel) => "Borde Fresnel",
        (Lang::Es, TextKey::SettingsGlow) => "Brillo de borde",
        (Lang::Es, TextKey::SettingsReflection) => "Reflejo",
        (Lang::Es, TextKey::SettingsBorderBrightness) => "Brillo del borde",
        (Lang::Es, TextKey::SettingsReducedMotion) => "Movimiento reducido",
        (Lang::Es, TextKey::SettingsReducedTransparency) => "Transparencia reducida",
        (Lang::Es, TextKey::SettingsSaveCustom) => "Guardar",
        (Lang::Es, TextKey::SettingsExportTheme) => "Exportar",
        (Lang::Es, TextKey::SettingsImportTheme) => "Importar",
        (Lang::Es, TextKey::SettingsResetPreset) => "Restablecer",
        (Lang::Es, TextKey::SettingsSystemMonospace) => "Monoespaciada sistema",
        (Lang::Es, TextKey::SettingsOn) => "ON",
        (Lang::Es, TextKey::SettingsOff) => "OFF",
        (Lang::Es, TextKey::MenuCopy) => "Copiar",
        (Lang::Es, TextKey::MenuPaste) => "Pegar",
        (Lang::Es, TextKey::MenuSearch) => "Buscar",
        (Lang::Es, TextKey::MenuNewTab) => "Nueva Pestaña",
        (Lang::Es, TextKey::MenuNewPanel) => "Nuevo Panel",
        (Lang::Es, TextKey::MenuToggleFocus) => "Alternar Enfoque",
        (Lang::Es, TextKey::MenuCloseTab) => "Cerrar Pestaña",
        (Lang::Es, TextKey::HelpTitle) => "PRISM Terminal - Atajos",
        (Lang::Es, TextKey::HelpCloseHint) => "Presiona ESC o haz clic para cerrar",
        (Lang::Es, TextKey::SearchPrompt) => "Buscar: ",
        (Lang::Es, TextKey::SearchHints) => "Escribe para buscar, ESC para cerrar, Intro para ir",
        (Lang::Es, TextKey::SearchNoMatches) => "No se encontraron resultados",
        (Lang::Es, TextKey::ToastCopied) => "Copiado al portapapeles",
        (Lang::Es, TextKey::ToastPasted) => "Pegado",
        (Lang::Es, TextKey::ToastNothingSelected) => "Nada seleccionado",
        (Lang::Es, TextKey::ToastClipboardUnavailable) => "Portapapeles no disponible",
        (Lang::Es, TextKey::ToastAutoPanelOn) => "Panel automático: ON",
        (Lang::Es, TextKey::ToastAutoPanelOff) => "Panel automático: OFF",
        (Lang::Es, TextKey::ToastFontPrefix) => "Fuente: ",
        (Lang::Es, TextKey::ToastGlassPrefix) => "Vidrio: ",
        (Lang::Es, TextKey::ToastLanguagePrefix) => "Idioma: ",
        (Lang::Es, TextKey::ToastUrlOpened) => "URL abierta",
        (Lang::Es, TextKey::ToastFocusOn) => "Modo enfoque: ON",
        (Lang::Es, TextKey::ToastFocusOff) => "Modo enfoque: OFF",
        (Lang::Es, TextKey::ToastThemeSaved) => "Tema personalizado guardado",
        (Lang::Es, TextKey::ToastThemeExported) => "Tema exportado",
        (Lang::Es, TextKey::ToastThemeImported) => "Tema importado",
        (Lang::Es, TextKey::ToastThemeImportFailed) => "Error al importar tema",
        (Lang::Es, TextKey::ToastPresetReset) => "Tema restablecido",
        (Lang::Es, TextKey::ToastThemePrefix) => "Tema: ",

        (Lang::Fr, TextKey::HudOrbit) => "Orbite",
        (Lang::Fr, TextKey::HudFlip) => "Basculement",
        (Lang::Fr, TextKey::HudGrid) => "Grille",
        (Lang::Fr, TextKey::HudFocus) => "Mise au point",
        (Lang::Fr, TextKey::HudNewPanel) => "Nouveau panneau",
        (Lang::Fr, TextKey::HudNewTab) => "Nouvel onglet",
        (Lang::Fr, TextKey::HudHelp) => "Aide",
        (Lang::Fr, TextKey::HudSettings) => "Options",
        (Lang::Fr, TextKey::SettingsTitle) => "Paramètres PRISM - Profil Verre",
        (Lang::Fr, TextKey::SettingsCloseHint) => "Échap ou clic extérieur pour fermer",
        (Lang::Fr, TextKey::SettingsPreset) => "Préréglage",
        (Lang::Fr, TextKey::SettingsFontFamily) => "Police",
        (Lang::Fr, TextKey::SettingsFontSize) => "Taille de police",
        (Lang::Fr, TextKey::SettingsLineHeight) => "Hauteur de ligne",
        (Lang::Fr, TextKey::SettingsGlassDensity) => "Densité du verre",
        (Lang::Fr, TextKey::SettingsWindowOpacity) => "Opacité fenêtre",
        (Lang::Fr, TextKey::SettingsFresnel) => "Bord Fresnel",
        (Lang::Fr, TextKey::SettingsGlow) => "Lueur des bords",
        (Lang::Fr, TextKey::SettingsReflection) => "Réflexion",
        (Lang::Fr, TextKey::SettingsBorderBrightness) => "Luminosité bordure",
        (Lang::Fr, TextKey::SettingsReducedMotion) => "Mouvement réduit",
        (Lang::Fr, TextKey::SettingsReducedTransparency) => "Transparence réduite",
        (Lang::Fr, TextKey::SettingsSaveCustom) => "Enregistrer",
        (Lang::Fr, TextKey::SettingsExportTheme) => "Exporter",
        (Lang::Fr, TextKey::SettingsImportTheme) => "Importer",
        (Lang::Fr, TextKey::SettingsResetPreset) => "Réinitialiser",
        (Lang::Fr, TextKey::SettingsSystemMonospace) => "Monospace système",
        (Lang::Fr, TextKey::SettingsOn) => "ON",
        (Lang::Fr, TextKey::SettingsOff) => "OFF",
        (Lang::Fr, TextKey::MenuCopy) => "Copier",
        (Lang::Fr, TextKey::MenuPaste) => "Coller",
        (Lang::Fr, TextKey::MenuSearch) => "Rechercher",
        (Lang::Fr, TextKey::MenuNewTab) => "Nouvel onglet",
        (Lang::Fr, TextKey::MenuNewPanel) => "Nouveau panneau",
        (Lang::Fr, TextKey::MenuToggleFocus) => "Basculer la mise au point",
        (Lang::Fr, TextKey::MenuCloseTab) => "Fermer l'onglet",
        (Lang::Fr, TextKey::HelpTitle) => "PRISM Terminal - Raccourcis",
        (Lang::Fr, TextKey::HelpCloseHint) => "Appuyez sur ESC ou cliquez pour fermer",
        (Lang::Fr, TextKey::SearchPrompt) => "Rechercher : ",
        (Lang::Fr, TextKey::SearchHints) => {
            "Tapez pour rechercher, ESC pour fermer, Entrée pour aller"
        }
        (Lang::Fr, TextKey::SearchNoMatches) => "Aucun résultat trouvé",
        (Lang::Fr, TextKey::ToastCopied) => "Copié dans le presse-papiers",
        (Lang::Fr, TextKey::ToastPasted) => "Collé",
        (Lang::Fr, TextKey::ToastNothingSelected) => "Rien n'est sélectionné",
        (Lang::Fr, TextKey::ToastClipboardUnavailable) => "Presse-papiers indisponible",
        (Lang::Fr, TextKey::ToastAutoPanelOn) => "Panneau auto : ON",
        (Lang::Fr, TextKey::ToastAutoPanelOff) => "Panneau auto : OFF",
        (Lang::Fr, TextKey::ToastFontPrefix) => "Police : ",
        (Lang::Fr, TextKey::ToastGlassPrefix) => "Verre : ",
        (Lang::Fr, TextKey::ToastLanguagePrefix) => "Langue : ",
        (Lang::Fr, TextKey::ToastUrlOpened) => "URL ouverte",
        (Lang::Fr, TextKey::ToastFocusOn) => "Mode mise au point : ON",
        (Lang::Fr, TextKey::ToastFocusOff) => "Mode mise au point : OFF",
        (Lang::Fr, TextKey::ToastThemeSaved) => "Thème personnalisé enregistré",
        (Lang::Fr, TextKey::ToastThemeExported) => "Thème exporté",
        (Lang::Fr, TextKey::ToastThemeImported) => "Thème importé",
        (Lang::Fr, TextKey::ToastThemeImportFailed) => "Échec de l'import du thème",
        (Lang::Fr, TextKey::ToastPresetReset) => "Préréglage réinitialisé",
        (Lang::Fr, TextKey::ToastThemePrefix) => "Thème : ",
    }
}

/// Keyboard shortcut and description pairs for the help modal
pub fn help_rows(lang: Lang) -> &'static [(&'static str, &'static str)] {
    match lang {
        Lang::En => &[
            ("F1", "Toggle Orbit layout"),
            ("F2", "Toggle Flip layout"),
            ("F3", "Toggle Grid layout"),
            ("F4", "Toggle Focus mode"),
            ("Alt+Enter", "Toggle Focus mode"),
            ("Double-click tab", "Toggle Focus mode"),
            ("RMB drag", "Rotate/manipulate panels"),
            ("RMB click", "Context menu"),
            ("MMB click", "Paste primary selection"),
            ("Scroll / Shift+PgUp/Dn", "Scroll terminal"),
            ("Ctrl+Click", "Open URL under cursor"),
            ("Alt+←/→", "Previous/next panel"),
            ("Ctrl+Shift+N/T/W", "New panel/tab/window"),
            ("Ctrl+Tab", "Cycle active tab"),
            ("Ctrl+Shift+C/V", "Copy/paste"),
            ("Ctrl+Shift+F", "Search terminal"),
            ("Ctrl+Shift+L", "Toggle language"),
            ("Ctrl+= / - / 0", "Zoom in/out/reset"),
            ("Ctrl+Shift+[ / ]", "Adjust glass"),
            ("Ctrl+Shift+A", "Toggle auto-panel"),
            ("Ctrl+,", "Toggle settings panel"),
            ("Ctrl+Shift+P", "Cycle theme preset"),
            ("F12 / Ctrl+Shift+H", "Toggle Help overlay"),
            ("Ctrl+Shift+Q", "Quit"),
            ("Touch swipe/pinch", "Navigate & zoom"),
        ],
        Lang::Pl => &[
            ("F1", "Przełącz układ Orbita"),
            ("F2", "Przełącz układ Obrót"),
            ("F3", "Przełącz układ Siatka"),
            ("F4", "Przełącz tryb Skupienie"),
            ("Alt+Enter", "Przełącz tryb Skupienie"),
            ("Podwójne kliknięcie karty", "Przełącz tryb Skupienie"),
            ("Przeciągnięcie RMB", "Obróć/manipuluj panelami"),
            ("Kliknięcie RMB", "Menu kontekstowe"),
            ("Kliknięcie MMB", "Wklej główny wybór"),
            ("Scroll / Shift+PgUp/Dn", "Przewiń terminal"),
            ("Ctrl+LPM", "Otwórz adres URL pod kursorem"),
            ("Alt+←/→", "Poprzedni/następny panel"),
            ("Ctrl+Shift+N/T/W", "Nowy panel/karta/okno"),
            ("Ctrl+Tab", "Następna karta"),
            ("Ctrl+Shift+C/V", "Kopiuj/wklej"),
            ("Ctrl+Shift+F", "Szukaj w terminalu"),
            ("Ctrl+Shift+L", "Przełącz język"),
            ("Ctrl+= / - / 0", "Powiększ/pomniejsz/reset"),
            ("Ctrl+Shift+[ / ]", "Dostosuj szkło"),
            ("Ctrl+Shift+A", "Przełącz auto-panel"),
            ("Ctrl+,", "Przełącz panel ustawień"),
            ("Ctrl+Shift+P", "Zmień motyw"),
            ("F12 / Ctrl+Shift+H", "Przełącz nakładkę Pomocy"),
            ("Ctrl+Shift+Q", "Wyjdź"),
            ("Dotyk pociągnięcie/zściskanie", "Nawiguj i powiększaj"),
        ],
        Lang::De => &[
            ("F1", "Umlaufbahn-Layout umschalten"),
            ("F2", "Flip-Layout umschalten"),
            ("F3", "Gitter-Layout umschalten"),
            ("F4", "Fokusmodus umschalten"),
            ("Alt+Enter", "Fokusmodus umschalten"),
            ("Doppelklick auf Tab", "Fokusmodus umschalten"),
            ("RMB Drag", "Panels rotieren/manipulieren"),
            ("RMB Klick", "Kontextmenü"),
            ("MMB Klick", "Primäre Auswahl einfügen"),
            ("Scroll / Shift+BildAb/Auf", "Terminal scrollen"),
            ("Ctrl+Click", "URL unter Cursor öffnen"),
            ("Alt+←/→", "Vorheriges/nächstes Panel"),
            ("Ctrl+Shift+N/T/W", "Neues Panel/Tab/Fenster"),
            ("Ctrl+Tab", "Nächster Tab"),
            ("Ctrl+Shift+C/V", "Kopieren/einfügen"),
            ("Ctrl+Shift+F", "Terminal durchsuchen"),
            ("Ctrl+Shift+L", "Sprache umschalten"),
            ("Ctrl+= / - / 0", "Vergrößern/verkleinern/zurücksetzen"),
            ("Ctrl+Shift+[ / ]", "Glas anpassen"),
            ("Ctrl+Shift+A", "Auto-Panel umschalten"),
            ("Ctrl+,", "Einstellungsfenster umschalten"),
            ("Ctrl+Shift+P", "Theme-Vorlage wechseln"),
            ("F12 / Ctrl+Shift+H", "Hilfe-Overlay umschalten"),
            ("Ctrl+Shift+Q", "Beenden"),
            ("Touch Wisch/Zoomgeste", "Navigieren und zoomen"),
        ],
        Lang::Es => &[
            ("F1", "Alternar diseño Órbita"),
            ("F2", "Alternar diseño Girar"),
            ("F3", "Alternar diseño Cuadrícula"),
            ("F4", "Alternar modo Enfoque"),
            ("Alt+Enter", "Alternar modo Enfoque"),
            ("Doble clic en pestaña", "Alternar modo Enfoque"),
            ("Arrastre RMB", "Rotar/manipular paneles"),
            ("Clic RMB", "Menú contextual"),
            ("Clic MMB", "Pegar selección primaria"),
            ("Desplazamiento / Shift+AvPág/RePág", "Desplazar terminal"),
            ("Ctrl+Click", "Abrir URL bajo cursor"),
            ("Alt+←/→", "Panel anterior/siguiente"),
            ("Ctrl+Shift+N/T/V", "Nuevo panel/pestaña/ventana"),
            ("Ctrl+Tab", "Siguiente pestaña"),
            ("Ctrl+Shift+C/V", "Copiar/pegar"),
            ("Ctrl+Shift+F", "Buscar en terminal"),
            ("Ctrl+Shift+L", "Alternar idioma"),
            ("Ctrl+= / - / 0", "Zoom in/out/restablecer"),
            ("Ctrl+Shift+[ / ]", "Ajustar vidrio"),
            ("Ctrl+Shift+A", "Alternar panel automático"),
            ("Ctrl+,", "Alternar panel de ajustes"),
            ("Ctrl+Shift+P", "Cambiar tema"),
            ("F12 / Ctrl+Shift+H", "Alternar superposición de Ayuda"),
            ("Ctrl+Shift+Q", "Salir"),
            (
                "Gesto táctil de deslizamiento/pellizco",
                "Navegar y ampliar",
            ),
        ],
        Lang::Fr => &[
            ("F1", "Basculer disposition Orbite"),
            ("F2", "Basculer disposition Basculement"),
            ("F3", "Basculer disposition Grille"),
            ("F4", "Basculer mode Mise au point"),
            ("Alt+Entrée", "Basculer mode Mise au point"),
            ("Double-clic sur onglet", "Basculer mode Mise au point"),
            ("Glisser RMB", "Faire tourner/manipuler les panneaux"),
            ("Clic RMB", "Menu contextuel"),
            ("Clic MMB", "Coller la sélection primaire"),
            (
                "Défilement / Maj+PgSuiv/PgPréc",
                "Faire défiler le terminal",
            ),
            ("Ctrl+Clic", "Ouvrir l'URL sous le curseur"),
            ("Alt+←/→", "Panneau précédent/suivant"),
            ("Ctrl+Maj+N/T/F", "Nouveau panneau/onglet/fenêtre"),
            ("Ctrl+Tab", "Onglet suivant"),
            ("Ctrl+Maj+C/V", "Copier/coller"),
            ("Ctrl+Maj+F", "Rechercher dans le terminal"),
            ("Ctrl+Maj+L", "Basculer la langue"),
            ("Ctrl+= / - / 0", "Zoom avant/arrière/réinitialiser"),
            ("Ctrl+Maj+[ / ]", "Ajuster le verre"),
            ("Ctrl+Maj+A", "Basculer panneau automatique"),
            ("Ctrl+,", "Basculer le panneau d'options"),
            ("Ctrl+Maj+P", "Changer de thème"),
            ("F12 / Ctrl+Maj+H", "Basculer l'aide superposée"),
            ("Ctrl+Maj+Q", "Quitter"),
            ("Geste tactile glissement/pincement", "Naviguer et agrandir"),
        ],
    }
}

/// Detect language from multiple sources with priority: CLI → config → omarchy → LC_ALL → LANG → En
pub fn detect_language(
    cli_lang: Option<&str>,
    config_lang: Option<Lang>,
    omarchy_lang_path: Option<&Path>,
    env_lc_all: Option<&str>,
    env_lang: Option<&str>,
) -> Lang {
    // 1. CLI --lang argument
    if let Some(cli) = cli_lang {
        if let Some(lang) = Lang::parse_loose(cli) {
            return lang;
        }
    }

    // 2. config.toml language
    if let Some(cfg) = config_lang {
        return cfg;
    }

    // 3. ~/.config/omarchy/language file
    if let Some(path) = omarchy_lang_path {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Some(lang) = Lang::parse_loose(&content) {
                return lang;
            }
        }
    }

    // 4. LC_ALL environment variable
    if let Some(lc_all) = env_lc_all {
        if let Some(lang) = Lang::parse_loose(lc_all) {
            return lang;
        }
    }

    // 5. LANG environment variable
    if let Some(lang_env) = env_lang {
        if let Some(lang) = Lang::parse_loose(lang_env) {
            return lang;
        }
    }

    // Fallback
    Lang::En
}

/// Convenience function: detect language from CLI args and config only
pub fn detect_system_language(cli_lang: Option<&str>, config_lang: Option<Lang>) -> Lang {
    detect_language(cli_lang, config_lang, None, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lang_code() {
        assert_eq!(Lang::En.code(), "en");
        assert_eq!(Lang::Pl.code(), "pl");
        assert_eq!(Lang::De.code(), "de");
        assert_eq!(Lang::Es.code(), "es");
        assert_eq!(Lang::Fr.code(), "fr");
    }

    #[test]
    fn test_lang_badge() {
        assert_eq!(Lang::En.badge(), "EN");
        assert_eq!(Lang::Pl.badge(), "PL");
        assert_eq!(Lang::De.badge(), "DE");
        assert_eq!(Lang::Es.badge(), "ES");
        assert_eq!(Lang::Fr.badge(), "FR");
    }

    #[test]
    fn test_lang_next() {
        assert_eq!(Lang::En.next(), Lang::Pl);
        assert_eq!(Lang::Pl.next(), Lang::De);
        assert_eq!(Lang::De.next(), Lang::Es);
        assert_eq!(Lang::Es.next(), Lang::Fr);
        assert_eq!(Lang::Fr.next(), Lang::En);
    }

    #[test]
    fn test_lang_parse_loose() {
        assert_eq!(Lang::parse_loose("en"), Some(Lang::En));
        assert_eq!(Lang::parse_loose("EN"), Some(Lang::En));
        assert_eq!(Lang::parse_loose("en_US"), Some(Lang::En));
        assert_eq!(Lang::parse_loose("en-US"), Some(Lang::En));
        assert_eq!(Lang::parse_loose("en_US.UTF-8"), Some(Lang::En));

        assert_eq!(Lang::parse_loose("pl"), Some(Lang::Pl));
        assert_eq!(Lang::parse_loose("pl_PL"), Some(Lang::Pl));
        assert_eq!(Lang::parse_loose("pl_PL.UTF-8"), Some(Lang::Pl));

        assert_eq!(Lang::parse_loose("de-DE"), Some(Lang::De));
        assert_eq!(Lang::parse_loose("es_ES"), Some(Lang::Es));
        assert_eq!(Lang::parse_loose("fr_FR"), Some(Lang::Fr));

        assert_eq!(Lang::parse_loose("xx"), None);
        assert_eq!(Lang::parse_loose(""), None);
    }

    const ALL_KEYS: &[TextKey] = &[
        TextKey::HudOrbit,
        TextKey::HudFlip,
        TextKey::HudGrid,
        TextKey::HudFocus,
        TextKey::HudNewPanel,
        TextKey::HudNewTab,
        TextKey::HudHelp,
        TextKey::HudSettings,
        TextKey::SettingsTitle,
        TextKey::SettingsCloseHint,
        TextKey::SettingsPreset,
        TextKey::SettingsFontFamily,
        TextKey::SettingsFontSize,
        TextKey::SettingsLineHeight,
        TextKey::SettingsGlassDensity,
        TextKey::SettingsWindowOpacity,
        TextKey::SettingsFresnel,
        TextKey::SettingsGlow,
        TextKey::SettingsReflection,
        TextKey::SettingsBorderBrightness,
        TextKey::SettingsReducedMotion,
        TextKey::SettingsReducedTransparency,
        TextKey::SettingsSaveCustom,
        TextKey::SettingsExportTheme,
        TextKey::SettingsImportTheme,
        TextKey::SettingsResetPreset,
        TextKey::SettingsSystemMonospace,
        TextKey::SettingsOn,
        TextKey::SettingsOff,
        TextKey::MenuCopy,
        TextKey::MenuPaste,
        TextKey::MenuSearch,
        TextKey::MenuNewTab,
        TextKey::MenuNewPanel,
        TextKey::MenuToggleFocus,
        TextKey::MenuCloseTab,
        TextKey::HelpTitle,
        TextKey::HelpCloseHint,
        TextKey::SearchPrompt,
        TextKey::SearchHints,
        TextKey::SearchNoMatches,
        TextKey::ToastCopied,
        TextKey::ToastPasted,
        TextKey::ToastNothingSelected,
        TextKey::ToastClipboardUnavailable,
        TextKey::ToastAutoPanelOn,
        TextKey::ToastAutoPanelOff,
        TextKey::ToastFontPrefix,
        TextKey::ToastGlassPrefix,
        TextKey::ToastLanguagePrefix,
        TextKey::ToastUrlOpened,
        TextKey::ToastFocusOn,
        TextKey::ToastFocusOff,
        TextKey::ToastThemeSaved,
        TextKey::ToastThemeExported,
        TextKey::ToastThemeImported,
        TextKey::ToastThemeImportFailed,
        TextKey::ToastPresetReset,
        TextKey::ToastThemePrefix,
    ];

    #[test]
    fn test_tr_all_keys_en() {
        for key in ALL_KEYS {
            let text = tr(Lang::En, *key);
            assert!(!text.is_empty(), "TextKey {:?} is empty in English", key);
        }
    }

    #[test]
    fn test_tr_all_keys_all_langs() {
        for lang in &[Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            for key in ALL_KEYS {
                let text = tr(*lang, *key);
                assert!(!text.is_empty(), "TextKey {:?} is empty in {:?}", key, lang);
            }
        }
    }

    #[test]
    fn test_help_rows_all_langs() {
        for lang in &[Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            let rows = help_rows(*lang);
            assert!(!rows.is_empty(), "help_rows is empty for {:?}", lang);
            for (shortcut, desc) in rows {
                assert!(!shortcut.is_empty(), "Shortcut is empty in {:?}", lang);
                assert!(
                    !desc.is_empty(),
                    "Description is empty for {:?} {:?}",
                    lang,
                    shortcut
                );
            }
        }
    }

    #[test]
    fn test_detect_language_priority() {
        assert_eq!(detect_system_language(Some("fr"), Some(Lang::En)), Lang::Fr);
        assert_eq!(detect_system_language(None, Some(Lang::De)), Lang::De);
        assert_eq!(detect_system_language(None, None), Lang::En);
    }
}
