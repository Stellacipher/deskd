//! What each change needs: the questions to the user, and the conflicts to settle.

use crate::binds::{
    Bind, Changes, Custom, Keys, Line, Mod, Number, clashes, effective, pretty, rivals,
};

/// An answer to choose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Swap,
    Replace,
    Continue,
    Cancel,
}

impl Choice {
    pub fn text(self) -> &'static str {
        match self {
            Self::Swap => "Swap",
            Self::Replace => "Replace",
            Self::Continue => "Continue",
            Self::Cancel => "Cancel",
        }
    }

    pub fn letter(self) -> char {
        match self {
            Self::Swap => 's',
            Self::Replace => 'r',
            Self::Continue => 'y',
            Self::Cancel => 'n',
        }
    }
}

/// Answers the questions. None means cancelled.
pub trait User {
    async fn choose(&self, question: &str, choices: &[Choice]) -> Option<Choice>;
    async fn text(&self, what: &str, now: &str) -> Option<Line>;
    /// Keys that are pressed, for the bind with this name.
    async fn keys(&self, name: &str) -> Option<Keys>;
    /// Save changes. The error is what went wrong.
    async fn save(&self, changes: Changes) -> Result<(), String>;
}

/// What can be done with a bind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    ChangeKeys,
    EditName,
    EditCommand,
    Enable,
    Disable,
    Delete,
    Reset,
}

impl Action {
    pub fn text(self) -> &'static str {
        match self {
            Self::ChangeKeys => "Change keys",
            Self::EditName => "Edit name",
            Self::EditCommand => "Edit command",
            Self::Enable => "Enable",
            Self::Disable => "Disable",
            Self::Delete => "Delete",
            Self::Reset => "Reset to default",
        }
    }

    pub fn all_for(bind: &Bind) -> Vec<Self> {
        if bind.readonly {
            return Vec::new();
        }
        let is_custom = Number::of(&bind.id).is_some();
        let mut actions = vec![Self::ChangeKeys];
        if is_custom {
            actions.extend([Self::EditName, Self::EditCommand]);
        }
        actions.push(if bind.off {
            Self::Enable
        } else {
            Self::Disable
        });
        if is_custom {
            actions.push(Self::Delete);
        } else if bind.off || bind.keys != bind.default {
            actions.push(Self::Reset);
        }
        actions
    }
}

/// Changes keybinds. Each action returns how it ended, or None if it was cancelled.
pub struct Editor<U> {
    pub declared: Vec<Bind>,
    pub changes: Changes,
    pub user: U,
}

impl<U: User> Editor<U> {
    pub async fn run(&self, action: Action, bind: &Bind) -> Option<String> {
        match action {
            Action::ChangeKeys => {
                let keys = self.user.keys(&bind.name).await?;
                self.activate(bind, with_keys(&self.changes, bind, keys))
                    .await
            }
            Action::Reset => {
                let mut changes = self.changes.clone();
                changes.off.remove(&bind.id);
                changes.keys.remove(&bind.id);
                self.activate(bind, changes).await
            }
            Action::Enable => {
                let mut changes = self.changes.clone();
                changes.off.remove(&bind.id);
                self.activate(bind, changes).await
            }
            Action::Disable => {
                self.allowed(&[bind]).await?;
                let mut changes = self.changes.clone();
                changes.off.insert(bind.id.clone());
                self.save(changes).await
            }
            Action::EditName => self.edit(bind, "Name", |custom| &mut custom.name).await,
            Action::EditCommand => {
                self.edit(bind, "Command", |custom| &mut custom.command)
                    .await
            }
            Action::Delete => {
                let mut changes = self.changes.clone();
                changes.custom.remove(&Number::of(&bind.id)?);
                changes.keys.remove(&bind.id);
                changes.off.remove(&bind.id);
                self.save(changes).await
            }
        }
    }

    async fn save(&self, changes: Changes) -> Option<String> {
        Some(match self.user.save(changes).await {
            Ok(()) => "Saved".into(),
            Err(problem) => format!("Undone: {problem}"),
        })
    }

    /// Ask before touching a bind that opens one of the menus. None: better not.
    async fn allowed(&self, binds: &[&Bind]) -> Option<()> {
        let names = names(binds.iter().copied().filter(|bind| bind.protected));
        if names.is_empty() {
            return Some(());
        }
        let question = format!("This changes how you open: {names}");
        self.go_on(&question).await
    }

    async fn go_on(&self, question: &str) -> Option<()> {
        let choices = [Choice::Cancel, Choice::Continue];
        let choice = self.user.choose(question, &choices).await?;
        (choice == Choice::Continue).then_some(())
    }

    /// Save changes that put a bind on new keys, after settling any conflict. `bind` is
    /// its state before.
    async fn activate(&self, bind: &Bind, mut changes: Changes) -> Option<String> {
        let binds = effective(&self.declared, &changes);
        let others = rivals(&binds, changes.mod_key, &bind.id);
        if let Some(first) = others.first() {
            let is_readonly = others.iter().any(|other| other.readonly);
            // Media keys can't be given to another bind.
            let own = Keys::try_from(bind.keys.clone()).ok();
            let own = own.filter(|_| others.len() == 1 && !bind.off && !is_readonly);
            let mut choices = Vec::new();
            if own.is_some() {
                choices.push(Choice::Swap);
            }
            if !is_readonly {
                choices.push(Choice::Replace);
            }
            choices.push(Choice::Cancel);
            let question = format!(
                "{} is used by: {}{}",
                pretty(&first.keys, changes.mod_key),
                names(&others),
                if is_readonly { " (read-only)" } else { "" }
            );
            match (self.user.choose(&question, &choices).await?, own) {
                (Choice::Swap, Some(own)) => changes = with_keys(&changes, first, own),
                (Choice::Replace, _) => {
                    let ids = others.iter().map(|other| other.id.clone());
                    changes.off.extend(ids);
                }
                _ => return None,
            }
        }
        let touched: Vec<&Bind> = [bind].into_iter().chain(&others).collect();
        self.allowed(&touched).await?;
        self.save(changes).await
    }

    async fn edit(
        &self,
        bind: &Bind,
        what: &str,
        field: fn(&mut Custom) -> &mut Line,
    ) -> Option<String> {
        let mut changes = self.changes.clone();
        let field = field(changes.custom.get_mut(&Number::of(&bind.id)?)?);
        *field = self.user.text(what, field).await?;
        self.save(changes).await
    }

    /// Add a command.
    pub async fn add(&self) -> Option<String> {
        let name = self.user.text("Name", "").await?;
        let command = self.user.text("Command", "").await?;
        let keys = self.user.keys(&name).await?;
        let last = self.changes.custom.keys().last();
        let number = Number(last.map_or(0, |last| last.0) + 1);
        let bind = Bind {
            id: number.id(),
            name: name.to_string(),
            keys: keys.to_string(),
            off: true, // it has no keys yet that it could swap
            ..Bind::default()
        };
        let mut changes = self.changes.clone();
        // From one that was deleted in the file only.
        changes.off.remove(&bind.id);
        changes.keys.remove(&bind.id);
        let custom = Custom {
            keys,
            name,
            command,
        };
        changes.custom.insert(number, custom);
        self.activate(&bind, changes).await
    }

    pub async fn change_mod(&self, to: Mod) -> Option<String> {
        if to == self.changes.mod_key {
            return None;
        }
        let changes = Changes {
            mod_key: to,
            ..self.changes.clone()
        };
        let clashes = clashes(&effective(&self.declared, &changes), to);
        if !clashes.is_empty() {
            let clashes = clashes
                .iter()
                .map(|group| format!("{} ({})", pretty(&group[0].keys, to), names(group)));
            let clashes = clashes.collect::<Vec<_>>().join(", ");
            let name = to.name();
            return Some(format!(
                "{name} would put these on the same keys: {clashes}"
            ));
        }
        let warning = if to == Mod::Alt {
            " It takes over app shortcuts such as Alt+F."
        } else {
            ""
        };
        let question = format!("Use {} for every mod keybind?{warning}", to.name());
        self.go_on(&question).await?;
        self.save(changes).await
    }
}

fn names<'a>(binds: impl IntoIterator<Item = &'a Bind>) -> String {
    let names = binds.into_iter().map(|bind| bind.name.as_str());
    names.collect::<Vec<_>>().join(", ")
}

/// Changes with a bind enabled on these keys.
fn with_keys(changes: &Changes, bind: &Bind, keys: Keys) -> Changes {
    let mut new = changes.clone();
    new.off.remove(&bind.id);
    new.keys.remove(&bind.id);
    let custom = Number::of(&bind.id).and_then(|number| new.custom.get_mut(&number));
    if let Some(custom) = custom {
        custom.keys = keys;
    } else if *keys != *bind.default {
        new.keys.insert(bind.id.clone(), keys);
    }
    new
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use deskd_ui::glib::MainContext;

    use super::*;
    use crate::binds::tests::{changes, declared};

    /// Gives the prepared answers. An empty one cancels.
    #[derive(Default)]
    struct Script {
        answers: RefCell<Vec<&'static str>>,
        questions: RefCell<Vec<String>>,
        choices: RefCell<Vec<Choice>>,
        saved: RefCell<Vec<Changes>>,
        problem: Option<&'static str>,
    }

    impl Script {
        fn next(&self) -> Option<String> {
            let answer = self.answers.borrow_mut().remove(0);
            (!answer.is_empty()).then(|| answer.to_owned())
        }
    }

    impl User for Script {
        async fn choose(&self, question: &str, choices: &[Choice]) -> Option<Choice> {
            self.questions.borrow_mut().push(question.to_owned());
            self.choices.replace(choices.to_vec());
            let answer = self.next()?;
            let choice = choices.iter().find(|choice| choice.text() == answer);
            Some(*choice.expect("the answer is offered"))
        }

        async fn text(&self, _: &str, _: &str) -> Option<Line> {
            Some(self.next()?.try_into().unwrap())
        }

        async fn keys(&self, _: &str) -> Option<Keys> {
            Some(self.next()?.try_into().unwrap())
        }

        async fn save(&self, changes: Changes) -> Result<(), String> {
            self.saved.borrow_mut().push(changes);
            self.problem
                .map_or(Ok(()), |problem| Err(problem.to_owned()))
        }
    }

    fn editor(lines: &str, answers: &[&'static str]) -> Editor<Script> {
        let user = Script {
            answers: RefCell::new(answers.to_vec()),
            ..Script::default()
        };
        Editor {
            declared: declared(),
            changes: changes(lines),
            user,
        }
    }

    fn wait<T>(work: impl Future<Output = T>) -> T {
        MainContext::new().block_on(work)
    }

    impl Editor<Script> {
        fn play(&self, id: &str, action: Action) -> Option<String> {
            let binds = effective(&self.declared, &self.changes);
            let bind = binds.iter().find(|bind| bind.id == id).unwrap();
            assert!(Action::all_for(bind).contains(&action), "{action:?}");
            let end = wait(self.run(action, bind));
            assert!(self.user.answers.borrow().is_empty(), "all were asked for");
            end
        }
    }

    /// What gets saved, if anything.
    fn edit(lines: &str, id: &str, action: Action, answers: &[&'static str]) -> Option<Changes> {
        let editor = editor(lines, answers);
        let end = editor.play(id, action);
        let saved = editor.user.saved.take().pop();
        assert_eq!(end.is_some(), saved.is_some());
        saved
    }

    use Action::*;

    #[test]
    fn changes_keys() {
        let new = edit("", "apps.term", ChangeKeys, &["MOD + T"]);
        assert_eq!(new, Some(changes("keys|apps.term|MOD + T")));
        assert_eq!(edit("", "apps.term", ChangeKeys, &[""]), None);
        // The default isn't a change.
        let new = edit(
            "keys|apps.term|MOD + T",
            "apps.term",
            ChangeKeys,
            &["MOD + Return"],
        );
        assert_eq!(new, Some(changes("")));
    }

    #[test]
    fn a_problem_is_reported() {
        let mut editor = editor("", &["MOD + T"]);
        editor.user.problem = Some("no");
        assert_eq!(editor.play("apps.term", ChangeKeys).unwrap(), "Undone: no");
    }

    #[test]
    fn settles_conflicts() {
        let change = |id, answers: &[&'static str]| edit("", id, ChangeKeys, answers);
        let taken = "MOD + SHIFT + F";
        assert_eq!(
            change("apps.term", &[taken, "Swap"]),
            Some(changes(
                "keys|apps.term|MOD + SHIFT + F\nkeys|apps.files|MOD + Return"
            ))
        );
        assert_eq!(
            change("apps.term", &[taken, "Replace"]),
            Some(changes("keys|apps.term|MOD + SHIFT + F\noff|apps.files"))
        );
        assert_eq!(change("apps.term", &[taken, "Cancel"]), None);
    }

    #[test]
    fn offers_only_what_is_possible() {
        let offered = |id, keys| {
            let editor = editor("", &[keys, "Cancel"]);
            editor.play(id, ChangeKeys);
            editor.user.choices.take()
        };
        // A media key can't be given to another bind.
        let choices = offered("media.mute", "MOD + SHIFT + F");
        assert_eq!(choices, [Choice::Replace, Choice::Cancel]);
        assert_eq!(offered("apps.term", "MOD + mouse:272"), [Choice::Cancel]);
    }

    #[test]
    fn asks_before_touching_a_menu_s_bind() {
        assert_eq!(edit("", "apps.menu", Disable, &["Cancel"]), None);
        let answers = ["MOD + D", "Replace", ""];
        assert_eq!(edit("", "apps.term", ChangeKeys, &answers), None);
        let new = edit("", "apps.menu", Disable, &["Continue"]);
        assert_eq!(new, Some(changes("off|apps.menu")));
    }

    #[test]
    fn enables_and_resets() {
        let moved = "keys|apps.term|MOD + T";
        let new = edit(&format!("{moved}\noff|apps.term"), "apps.term", Enable, &[]);
        assert_eq!(new, Some(changes(moved)));
        let new = edit("keys|media.mute|MOD + M", "media.mute", Reset, &[]);
        assert_eq!(new, Some(changes("")));
        // Another bind may have the keys by now.
        let taken = "keys|apps.files|MOD + Return\n";
        let new = edit(
            &format!("{taken}off|apps.term"),
            "apps.term",
            Enable,
            &["Replace"],
        );
        assert_eq!(new, Some(changes(&format!("{taken}off|apps.files"))));
        let new = edit(&format!("{taken}{moved}"), "apps.term", Reset, &["Swap"]);
        assert_eq!(new, Some(changes("keys|apps.files|MOD + T")));
    }

    #[test]
    fn readonly_offers_nothing() {
        assert!(Action::all_for(&declared()[4]).is_empty());
    }

    const MUSIC: &str = "custom|custom.1|MOD + M|Music|play\n";

    #[test]
    fn adds_a_command() {
        let add = |lines: &str, answers: &[&'static str]| {
            let editor = editor(lines, answers);
            wait(editor.add());
            assert!(editor.user.answers.borrow().is_empty());
            editor.user.saved.take().pop()
        };
        let three = "custom|custom.3|MOD + M|Music|play\n";
        assert_eq!(
            add(three, &["Notes", "vi", "MOD + N"]),
            Some(changes(&format!("{three}custom|custom.4|MOD + N|Notes|vi")))
        );
        let taken = "MOD + SHIFT + F";
        for answers in [
            &[""][..],
            &["Notes", ""],
            &["Notes", "vi", ""],
            &["Notes", "vi", taken, "Cancel"],
        ] {
            assert_eq!(add("", answers), None);
        }
    }

    #[test]
    fn edits_and_deletes_a_command() {
        let edit = |action, answers: &[&'static str]| {
            edit(&format!("{MUSIC}off|custom.1"), "custom.1", action, answers).unwrap()
        };
        let first = Number(1);
        assert_eq!(
            &*edit(EditCommand, &["stop"]).custom[&first].command,
            "stop"
        );
        assert_eq!(&*edit(EditName, &["Songs"]).custom[&first].name, "Songs");
        assert_eq!(
            &*edit(ChangeKeys, &["MOD + N"]).custom[&first].keys,
            "MOD + N"
        );
        assert_eq!(edit(Delete, &[]), Changes::default());
    }

    #[test]
    fn changes_the_mod_key() {
        let alt = editor("", &["Continue"]);
        wait(alt.change_mod(Mod::Alt));
        assert_eq!(alt.user.saved.take(), [changes("mod|ALT")]);
        assert!(alt.user.questions.take()[0].contains("Alt+F"));
        assert_eq!(wait(editor("", &[]).change_mod(Mod::Super)), None);

        let clash = editor("keys|apps.term|MOD + CTRL + D", &[]);
        let end = wait(clash.change_mod(Mod::CtrlAlt)).unwrap();
        assert!(end.contains("Terminal, Launcher"), "{end}");
        assert!(clash.user.saved.take().is_empty());
    }
}
