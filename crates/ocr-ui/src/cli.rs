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
    let (mut help, mut version) = (false, false);
    for arg in args {
        match arg.as_encoded_bytes() {
            b"-h" | b"--help" => help = true,
            b"-V" | b"--version" => version = true,
            // Everything after `--` is a plain argument.
            b"--" => break,
            [b'-', _, ..] => {
                return Err(format!(
                    "opzione non riconosciuta: {}",
                    arg.to_string_lossy()
                ));
            }
            // Anything else, such as a file from "Apri con…", is ignored as before.
            _ => {}
        }
    }
    Ok(match (help, version) {
        (true, _) => Action::Help,
        (false, true) => Action::Version,
        (false, false) => Action::Run,
    })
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
    fn unknown_options_are_rejected() {
        for args in [
            &["--verbose"][..],
            &["-x"],
            &["--version", "--debug"],
            &["--help", "--debug"],
            &["--debug", "--help"],
        ] {
            let err = parse_strs(args).unwrap_err();
            assert!(err.starts_with("opzione non riconosciuta"), "{err}");
        }
    }

    #[test]
    fn other_arguments_are_ignored() {
        assert_eq!(parse_strs(&["file.pdf"]), Ok(Action::Run));
        assert_eq!(parse_strs(&["-", ""]), Ok(Action::Run));
        assert_eq!(parse_strs(&["file.pdf", "--version"]), Ok(Action::Version));
        assert_eq!(parse_strs(&["--version", "--help"]), Ok(Action::Help));
        assert_eq!(parse_strs(&["--", "-scan.png", "--help"]), Ok(Action::Run));
        assert_eq!(parse_strs(&["-V", "--", "--debug"]), Ok(Action::Version));
    }

    #[test]
    fn help_shows_name_and_version() {
        assert!(help().starts_with(&format!("{APP_NAME} {APP_VERSION}\n")));
        assert!(help().contains("--version"));
    }
}
