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
};
