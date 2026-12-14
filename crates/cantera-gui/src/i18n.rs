//! Centralized UI strings for `cantera-gui` with English and Spanish locales.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    En,
    Es,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::En, Locale::Es];

    pub fn label(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::Es => "Español",
        }
    }

    pub fn strings(self) -> &'static Strings {
        match self {
            Locale::En => &EN,
            Locale::Es => &ES,
        }
    }
}

pub struct Strings {
    pub menu_file: &'static str,
    pub menu_edit: &'static str,
    pub menu_view: &'static str,
    pub open: &'static str,
    pub save_project: &'static str,
    pub save_project_as: &'static str,
    pub export: &'static str,
    pub export_world: &'static str,
    pub export_parts: &'static str,
    pub export_nbt_parts: &'static str,
    pub export_materials: &'static str,
    pub save_template: &'static str,
    pub anchor: &'static str,
    pub anchor_min: &'static str,
    pub anchor_bottom_center: &'static str,
    pub template_empty: &'static str,
    pub settings: &'static str,
    pub undo: &'static str,
    pub redo: &'static str,
    pub frame_model: &'static str,
    pub show_original: &'static str,
    pub no_original_hint: &'static str,
    pub language: &'static str,
    pub quit_title: &'static str,
    pub quit_prompt: &'static str,
    pub quit: &'static str,
    pub cancel: &'static str,
    pub dismiss: &'static str,
    pub appearance: &'static str,
    pub theme_dark: &'static str,
    pub theme_light: &'static str,
    pub drop_here: &'static str,
    pub formats_hint: &'static str,
    pub open_button: &'static str,
    pub section_model: &'static str,
    pub section_size: &'static str,
    pub section_fill: &'static str,
    pub section_blocks: &'static str,
    pub section_version: &'static str,
    pub conversion: &'static str,
    pub materials: &'static str,
    pub tools: &'static str,
}

pub static EN: Strings = Strings {
    menu_file: "File",
    menu_edit: "Edit",
    menu_view: "View",
    open: "Open… (Ctrl+O)",
    save_project: "Save project (Ctrl+S)",
    save_project_as: "Save project as…",
    export: "Export… (Ctrl+E)",
    export_world: "Export to Minecraft world…",
    export_parts: "Export split .litematic…",
    export_nbt_parts: "Export structure .nbt tiles (48)…",
    export_materials: "Export materials list…",
    save_template: "Save as template…",
    anchor: "Anchor",
    anchor_min: "Min corner",
    anchor_bottom_center: "Bottom centre",
    template_empty: "The region has no blocks to save",
    settings: "Settings…",
    undo: "Undo (Ctrl+Z)",
    redo: "Redo (Ctrl+Y)",
    frame_model: "Frame model (F)",
    show_original: "Show original model",
    no_original_hint: "Schematics have no original model",
    language: "Language",
    quit_title: "Quit cantera?",
    quit_prompt: "You have edits that were not exported. Quit anyway?",
    quit: "Quit",
    cancel: "Cancel",
    dismiss: "Dismiss",
    appearance: "Appearance",
    theme_dark: "Dark",
    theme_light: "Light",
    drop_here: "Drop a model or script here",
    formats_hint: ".glb .gltf .obj .stl · .schem .litematic · .py · .cantera",
    open_button: "Open…",
    section_model: "Model",
    section_size: "Size & orientation",
    section_fill: "Fill",
    section_blocks: "Blocks",
    section_version: "Minecraft version",
    conversion: "Conversion",
    materials: "Materials",
    tools: "Tools",
};

pub static ES: Strings = Strings {
    menu_file: "Archivo",
    menu_edit: "Editar",
    menu_view: "Ver",
    open: "Abrir… (Ctrl+O)",
    save_project: "Guardar proyecto (Ctrl+S)",
    save_project_as: "Guardar proyecto como…",
    export: "Exportar… (Ctrl+E)",
    export_world: "Exportar a mundo de Minecraft…",
    export_parts: "Exportar .litematic por partes…",
    export_nbt_parts: "Exportar bloques de estructura .nbt (48)…",
    export_materials: "Exportar lista de materiales…",
    save_template: "Guardar como plantilla…",
    anchor: "Ancla",
    anchor_min: "Esquina mínima",
    anchor_bottom_center: "Centro de la base",
    template_empty: "La región no tiene bloques que guardar",
    settings: "Ajustes…",
    undo: "Deshacer (Ctrl+Z)",
    redo: "Rehacer (Ctrl+Y)",
    frame_model: "Encuadrar modelo (F)",
    show_original: "Mostrar modelo original",
    no_original_hint: "Los schematics no tienen modelo original",
    language: "Idioma",
    quit_title: "¿Salir de cantera?",
    quit_prompt: "Tienes cambios sin exportar. ¿Salir de todos modos?",
    quit: "Salir",
    cancel: "Cancelar",
    dismiss: "Cerrar",
    appearance: "Apariencia",
    theme_dark: "Oscuro",
    theme_light: "Claro",
    drop_here: "Arrastra un modelo o script aquí",
    formats_hint: ".glb .gltf .obj .stl · .schem .litematic · .py · .cantera",
    open_button: "Abrir…",
    section_model: "Modelo",
    section_size: "Tamaño y orientación",
    section_fill: "Relleno",
    section_blocks: "Bloques",
    section_version: "Versión de Minecraft",
    conversion: "Conversión",
    materials: "Materiales",
    tools: "Herramientas",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_strings_are_translated() {
        for s in [&EN, &ES] {
            for v in [
                s.appearance,
                s.theme_dark,
                s.theme_light,
                s.drop_here,
                s.formats_hint,
                s.open_button,
                s.section_model,
                s.section_size,
                s.section_fill,
                s.section_blocks,
                s.section_version,
                s.conversion,
                s.materials,
                s.tools,
            ] {
                assert!(!v.is_empty());
            }
        }
        assert_ne!(EN.drop_here, ES.drop_here);
    }
}
