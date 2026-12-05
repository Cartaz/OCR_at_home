//! Command-line options: the interface itself takes none.

use std::ffi::OsString;

use ocr_core::constants::{APP_NAME, APP_VERSION};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Run,
    Help,
    Version,
}

/// Parses the arguments after the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Action, String> {
    let mut args = args.into_iter();
    let Some(arg) = args.next() else {
        return Ok(Action::Run);
    };
    let action = match arg.to_str() {
        Some("-h" | "--help") => Action::Help,
        Some("-V" | "--version") => Action::Version,
        _ => {
            return Err(format!(
                "argomento non riconosciuto: {}",
                arg.to_string_lossy()
            ));
        }
    };
    match args.next() {
        None => Ok(action),
        Some(extra) => Err(format!(
            "argomento non riconosciuto: {}",
            extra.to_string_lossy()
        )),
    }
}

pub fn version() -> String {
    format!("{APP_NAME} {APP_VERSION}")
}

pub fn help() -> String {
    format!(
        "{}\n\n\
         Uso: glm-ocr [OPZIONE]\n\n\
         Senza opzioni avvia l'interfaccia; se è già aperta, ne mostra la finestra.\n\n\
         Opzioni:\n  \
         -h, --help     mostra questo aiuto ed esce\n  \
         -V, --version  mostra la versione ed esce",
        version()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Action, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn options_are_recognized() {
        assert_eq!(parse_strs(&[]), Ok(Action::Run));
        assert_eq!(parse_strs(&["--help"]), Ok(Action::Help));
        assert_eq!(parse_strs(&["-h"]), Ok(Action::Help));
        assert_eq!(parse_strs(&["--version"]), Ok(Action::Version));
        assert_eq!(parse_strs(&["-V"]), Ok(Action::Version));
    }

    #[test]
    fn anything_else_is_rejected() {
        for args in [
            &["file.pdf"][..],
            &["--verbose"],
            &["--version", "x"],
            &[""],
        ] {
            let err = parse_strs(args).unwrap_err();
            assert!(err.starts_with("argomento non riconosciuto"), "{err}");
        }
    }

    #[test]
    fn help_shows_name_and_version() {
        assert!(help().starts_with(&format!("{APP_NAME} {APP_VERSION}\n")));
        assert!(help().contains("--version"));
    }
}
