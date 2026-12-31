//! Which speech models are being downloaded, what went wrong, and what to switch to afterwards: one record for both
//! windows, so that a model is never downloaded twice at once. Pure state; `lib.rs` does the downloading.
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Download {
    pub percent: u8,
    /// The language that was asked for.
    pub language: String,
    /// Set once it has failed. It can then be asked for again.
    pub error: Option<String>,
}

/// What both windows are told.
#[derive(Clone, Default, Serialize)]
pub struct Downloads {
    /// By model file: those running and those that failed.
    packs: BTreeMap<String, Download>,
    /// The language to switch to once its model is here.
    wanted: Option<String>,
    /// Models on disk that can't be loaded.
    #[serde(skip)]
    damaged: BTreeSet<String>,
}

impl Downloads {
    /// Asks for the model `file` to speak `language`. True if the caller is to download it: false if it is already
    /// being downloaded, and then only what to switch to changes.
    pub fn start(&mut self, file: &str, language: &str) -> bool {
        self.wanted = Some(language.into());
        if self.running(file) {
            return false;
        }
        // Asked again: what failed before is over.
        self.packs.insert(file.into(), Download { percent: 0, language: language.into(), error: None });
        true
    }

    pub fn running(&self, file: &str) -> bool {
        self.packs.get(file).is_some_and(|d| d.error.is_none())
    }

    /// Whether that is news.
    pub fn progress(&mut self, file: &str, percent: u8) -> bool {
        match self.packs.get_mut(file) {
            Some(d) if d.error.is_none() && percent > d.percent => {
                d.percent = percent;
                true
            }
            _ => false,
        }
    }

    /// The download of `file`, which has `languages`, has ended. The language to switch to now, if the user still
    /// wants one of them.
    pub fn finish(&mut self, file: &str, result: Result<(), String>, languages: &[String]) -> Option<String> {
        let wanted = self.wanted.take_if(|w| languages.contains(w));
        match result {
            Ok(()) => {
                self.packs.remove(file);
                self.damaged.remove(file);
                wanted
            }
            Err(error) => {
                if let Some(d) = self.packs.get_mut(file) {
                    d.error = Some(error);
                }
                None
            }
        }
    }

    /// The user picked a language: it wins over any download still running, and old failures are over.
    pub fn chosen(&mut self) {
        self.wanted = None;
        self.packs.retain(|_, d| d.error.is_none());
    }

    pub fn damaged(&self, file: &str) -> bool {
        self.damaged.contains(file)
    }

    /// Whether that is news.
    pub fn set_damaged(&mut self, file: &str, damaged: bool) -> bool {
        if damaged { self.damaged.insert(file.into()) } else { self.damaged.remove(file) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn langs(codes: &[&str]) -> Vec<String> {
        codes.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn a_model_is_downloaded_once_at_a_time() {
        let mut d = Downloads::default();
        assert!(d.start("fr-de", "fr"));
        assert!(d.progress("fr-de", 30));
        // from the other window, for the other language of the same model
        assert!(!d.start("fr-de", "de"));
        assert_eq!(d.packs["fr-de"].percent, 30);
        assert!(d.start("hi", "hi"));
        assert!(d.running("fr-de") && d.running("hi"));
        assert!(!d.progress("fr-de", 30));
    }

    #[test]
    fn the_language_asked_for_is_chosen_when_its_model_is_here() {
        let mut d = Downloads::default();
        d.start("fr-de", "fr");
        d.start("fr-de", "de");
        assert_eq!(d.finish("fr-de", Ok(()), &langs(&["fr", "de"])), Some("de".into()));
        assert!(d.packs.is_empty() && d.wanted.is_none());
    }

    #[test]
    fn a_late_finish_does_not_override_a_newer_choice() {
        let mut d = Downloads::default();
        d.start("fr-de", "fr");
        d.chosen();
        assert_eq!(d.finish("fr-de", Ok(()), &langs(&["fr", "de"])), None);
        // a newer download is a newer choice too, whichever ends first
        d.start("fr-de", "fr");
        d.start("hi", "hi");
        assert_eq!(d.finish("fr-de", Ok(()), &langs(&["fr", "de"])), None);
        assert_eq!(d.finish("hi", Ok(()), &langs(&["hi"])), Some("hi".into()));
    }

    #[test]
    fn a_failed_download_says_why_and_can_be_tried_again() {
        let mut d = Downloads::default();
        d.start("fr-de", "fr");
        d.progress("fr-de", 50);
        assert_eq!(d.finish("fr-de", Err("No internet".into()), &langs(&["fr", "de"])), None);
        assert_eq!(d.packs["fr-de"].error.as_deref(), Some("No internet"));
        assert!(d.wanted.is_none() && !d.running("fr-de"));
        assert!(!d.progress("fr-de", 90));
        assert!(d.start("fr-de", "fr"));
        assert_eq!(d.packs["fr-de"], Download { percent: 0, language: "fr".into(), error: None });
        assert_eq!(d.finish("fr-de", Ok(()), &langs(&["fr", "de"])), Some("fr".into()));
    }

    #[test]
    fn choosing_a_language_puts_old_failures_away_but_not_running_downloads() {
        let mut d = Downloads::default();
        d.start("fr-de", "fr");
        d.finish("fr-de", Err("no".into()), &langs(&["fr"]));
        d.start("hi", "hi");
        d.chosen();
        assert_eq!(d.packs.keys().collect::<Vec<_>>(), ["hi"]);
    }

    #[test]
    fn a_damaged_model_is_remembered_until_it_is_downloaded_again() {
        let mut d = Downloads::default();
        assert!(d.set_damaged("hi", true));
        assert!(!d.set_damaged("hi", true));
        d.start("hi", "hi");
        assert!(d.damaged("hi"));
        d.finish("hi", Ok(()), &langs(&["hi"]));
        assert!(!d.damaged("hi"));
    }
}
