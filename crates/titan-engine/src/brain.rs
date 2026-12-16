//! Where each of Benji's helpers runs, and so where the text it's given
//! goes: on this Mac, or to Anthropic. One place to read it, and to decide
//! it: Settings lists it, the bubbles and boxes say it, and the helpers ask
//! it which way to go.
//!
//! The rules:
//! - Each helper runs where the person chose. On this Mac unless they chose
//!   Claude for it, and only Fix my English can be given Claude today.
//!   Mail summaries never can: mail is private.
//! - Nothing falls back. A helper whose place can't run (no model yet, say)
//!   says so and stops; it never tries Claude instead.
//! - Benji's own chats are Claude sessions: always Anthropic, and listed so.

use crate::fix_english::Model;
use crate::local_model::{Choice, Engine};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Helper {
    FixEnglish,
    QuickAsk,
    Translate,
    /// Summaries of mail: private, so on this Mac only.
    Summarize,
    /// A Benji's chat: a Claude session.
    Chats,
}

impl Helper {
    pub const ALL: [Helper; 5] = [Helper::FixEnglish, Helper::QuickAsk, Helper::Translate, Helper::Summarize, Helper::Chats];

    pub fn name(self) -> &'static str {
        match self {
            Helper::FixEnglish => "Fix my English",
            Helper::QuickAsk => "Quick Ask",
            Helper::Translate => "Translate",
            Helper::Summarize => "Summarize mail",
            Helper::Chats => "Chats with a Benji",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Nothing leaves the Mac.
    ThisMac,
    /// The text goes to Anthropic, on the person's Claude account.
    Anthropic,
}

impl Place {
    /// How a bubble says it: "on this Mac", "sent to Anthropic".
    pub fn label(self) -> &'static str {
        match self {
            Place::ThisMac => "on this Mac",
            Place::Anthropic => "sent to Anthropic",
        }
    }
}

/// What the person chose, from their settings.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    pub fix_english: Model,
    /// `local-model`: which model on this Mac the helpers use.
    pub local: Choice,
}

/// Where a helper runs, and what runs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub helper: Helper,
    pub place: Place,
    /// "Qwen3.5-4B", "Claude Haiku", "Apple Translation", …
    pub by: String,
}

pub fn route(helper: Helper, choices: &Choices) -> Route {
    let (place, by) = match helper {
        Helper::FixEnglish => match &choices.fix_english {
            Model::Local(_) => (Place::ThisMac, local_name(choices)),
            Model::Haiku => (Place::Anthropic, "Claude Haiku".to_string()),
        },
        // The free model on this Mac only: there is no Claude for it.
        Helper::QuickAsk => (Place::ThisMac, local_name(choices)),
        Helper::Translate => (Place::ThisMac, "Apple Translation".to_string()),
        // Mail is private: the free model on this Mac only.
        Helper::Summarize => (Place::ThisMac, local_name(choices)),
        Helper::Chats => (Place::Anthropic, "Claude".to_string()),
    };
    Route { helper, place, by }
}

/// Every helper's route, in `Helper::ALL`'s order.
pub fn routes(choices: &Choices) -> Vec<Route> {
    Helper::ALL.iter().map(|&h| route(h, choices)).collect()
}

/// What a helper on this Mac runs: `local-model`'s choice, unless an older
/// `fix-english-model = file.gguf` names a file. Downloaded or not.
pub fn local_model(choices: &Choices) -> Engine {
    match &choices.fix_english {
        Model::Local(Some(path)) => Engine::File(path.clone()),
        _ => choices.local.engine(),
    }
}

fn local_name(choices: &Choices) -> String {
    match &choices.fix_english {
        Model::Local(Some(path)) => Choice::File(path.clone()).plain(),
        _ => choices.local.plain(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(choices: &Choices) -> Vec<(Helper, Place)> {
        routes(choices).into_iter().map(|r| (r.helper, r.place)).collect()
    }

    #[test]
    fn by_default_only_chats_go_to_anthropic() {
        let all = places(&Choices::default());
        assert_eq!(all.iter().filter(|(_, p)| *p == Place::Anthropic).map(|(h, _)| *h).collect::<Vec<_>>(), [Helper::Chats]);
    }

    #[test]
    fn choosing_haiku_sends_only_fix_my_english() {
        let all = places(&Choices { fix_english: Model::Haiku, ..Default::default() });
        assert_eq!(
            all.iter().filter(|(_, p)| *p == Place::Anthropic).map(|(h, _)| *h).collect::<Vec<_>>(),
            [Helper::FixEnglish, Helper::Chats]
        );
        assert_eq!(route(Helper::FixEnglish, &Choices { fix_english: Model::Haiku, ..Default::default() }).by, "Claude Haiku");
    }

    /// Whatever is chosen, Quick Ask, Translate and mail summaries never
    /// leave the Mac.
    #[test]
    fn quick_ask_translate_and_summaries_stay_on_the_mac() {
        for model in [Model::Local(None), Model::Local(Some("/m/x.gguf".into())), Model::Haiku] {
            let choices = Choices { fix_english: model, ..Default::default() };
            for helper in [Helper::QuickAsk, Helper::Translate, Helper::Summarize] {
                assert_eq!(route(helper, &choices).place, Place::ThisMac, "{helper:?}");
            }
        }
    }

    #[test]
    fn a_model_of_ones_own_is_named_and_used() {
        let choices = Choices { fix_english: Model::Local(Some("/m/mine.gguf".into())), ..Default::default() };
        assert_eq!(route(Helper::FixEnglish, &choices).by, "mine.gguf");
        assert_eq!(local_model(&choices), Engine::File("/m/mine.gguf".into()));
        // With Haiku for Fix my English, Quick Ask still has the model chosen.
        let medium = Choices { fix_english: Model::Haiku, local: Choice::Size(&crate::local_model::MEDIUM) };
        assert_eq!(local_model(&medium), Engine::File(crate::local_model::path_of(&crate::local_model::MEDIUM)));
        assert_eq!(route(Helper::QuickAsk, &medium).by, "Everyday model (Qwen 3.5 9B)");
    }
}
