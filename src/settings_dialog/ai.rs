//! Settings › AI: the tools that can be asked, what the editor offers, and the user's own commands.

use super::parts::{Section, caption, field, label, select_box, stacked, switch};
use super::{SettingsDialog, SettingsDialogEvent};
use crate::ai::{Ai, Phase, Status, UsageWindow};
use crate::assets::Icon;
use crate::hints::Control;
use crate::menu::{Entry, Item};
use crate::note_dialogs::{CommandDialog, CommandForm};
use crate::settings::{self, AiDelivery, AiProvider, MAX_AI_COMMANDS, MAX_AI_LANGUAGE, MAX_AI_PATH, Update};
use crate::text_field::{TextField, keep_within};
use crate::theme::ActiveTheme;
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, App, Context, Div, Entity, Focusable, FontWeight, IntoElement, Subscription, Task, Window,
    div, prelude::*, px,
};
use std::time::{SystemTime, UNIX_EPOCH};

const MODEL_LISTS: [&str; AiProvider::ALL.len()] =
    ["codex-model", "claude-model", "opencode-model", "gemini-model", "copilot-model", "apple-model"];

/// What is asked before something is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiQuestion {
    TurnOn(AiProvider),
    /// A command, by its id and name.
    Delete(String, String),
}

impl AiQuestion {
    /// Its title, what it means, and the button's name.
    pub fn words(&self) -> (String, String, &'static str) {
        let provider = match self {
            Self::Delete(_, name) => {
                let does = "This removes the command from the ⌘K menu.";
                return (format!("Delete \"{name}\"?"), does.into(), "Delete");
            }
            Self::TurnOn(provider) => *provider,
        };
        let title = provider.title();
        let account = |vendor| {
            format!(
                "Text you send with AI actions goes to {vendor} through your own {title} account and counts toward \
                 its usage limits. HackDesk turns off its tools, never reads or stores its keys, and runs it in a \
                 private empty folder."
            )
        };
        let access = match provider {
            AiProvider::Codex => account("OpenAI"),
            AiProvider::Claude => account("Anthropic"),
            AiProvider::Apple => "Text you send with AI actions stays on this Mac: the model built into macOS works \
                                  on it, with no account and no usage fees. The model is small, so it suits short \
                                  text and may make more mistakes."
                .into(),
            _ => format!(
                "Text you send with AI actions goes to {title} and the model provider it is set up with, and counts \
                 toward your usage there. HackDesk turns off its tools and runs it in a private folder."
            ),
        };
        let asks = match provider {
            AiProvider::Apple => "Let HackDesk use the AI model built into macOS?".into(),
            _ => format!("Let HackDesk run the {} command signed in on this computer?", provider.id()),
        };
        (asks, access, "Turn On")
    }
}

/// What the page knows of a provider.
#[derive(Default)]
struct Found {
    status: Option<Status>,
    /// Asks it how it is now.
    check: Option<Task<()>>,
}

pub struct AiPage {
    ai: Entity<Ai>,
    found: [Found; AiProvider::ALL.len()],
    /// To check once the settings that were just changed are saved.
    changed: Option<AiProvider>,
    /// Made when the page shows first, which is also when the tools are looked for.
    fields: Option<Fields>,
}

struct Fields {
    language: Entity<TextField>,
    paths: [Entity<TextField>; AiProvider::ALL.len()],
    _events: Vec<Subscription>,
}

impl AiPage {
    pub fn new(ai: Entity<Ai>) -> Self {
        Self { ai, found: Default::default(), changed: None, fields: None }
    }

    fn status(&self, provider: AiProvider) -> Option<&Status> {
        self.found[provider as usize].status.as_ref()
    }

    /// How a provider is, unless that is being found out.
    fn settled(&self, provider: AiProvider) -> Option<&Status> {
        let found = &self.found[provider as usize];
        found.status.as_ref().filter(|_| found.check.is_none())
    }

    /// Codex and Claude are always offered, the others once they are found on this computer.
    fn lists(&self, provider: AiProvider, settings: &settings::Ai) -> bool {
        let own = &settings.providers[provider];
        matches!(provider, AiProvider::Codex | AiProvider::Claude)
            || own.enabled
            || own.command_path.is_some()
            || self.status(provider).is_some_and(|status| status.command.is_some())
    }

    /// One line about a provider.
    fn describe(&self, provider: AiProvider) -> String {
        let Some(status) = self.settled(provider) else { return "Checking…".into() };
        match status.phase {
            Phase::Off => "Off".into(),
            Phase::NotInstalled => "Not installed".into(),
            Phase::SignInRequired => "Sign in required".into(),
            Phase::Failed => "Needs attention".into(),
            Phase::Ready => {
                let plan = status.plan.as_deref().unwrap_or("Ready");
                match status.models.len() {
                    0 => plan.into(),
                    count => format!("{plan} · {count} models"),
                }
            }
        }
    }
}

fn window_name(minutes: Option<u64>) -> String {
    match minutes.filter(|minutes| *minutes > 0) {
        None => "Usage window".into(),
        Some(minutes) if minutes % (24 * 60) == 0 => format!("{}-day window", minutes / (24 * 60)),
        Some(minutes) if minutes % 60 == 0 => format!("{}-hour window", minutes / 60),
        Some(minutes) => format!("{minutes}-minute window"),
    }
}

/// When a window starts again, `seconds` from now.
fn resets_in(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 30) / 60;
    let (days, hours) = (minutes / (24 * 60), minutes % (24 * 60) / 60);
    match (days, hours) {
        (0, 0) => format!("Resets in {minutes} min"),
        (0, _) => format!("Resets in {hours} hr {} min", minutes % 60),
        _ => format!("Resets in {days} d {hours} hr"),
    }
}

fn render_usage(window: &UsageWindow, cx: &App) -> Div {
    let colors = cx.colors();
    let left = (100. - window.used_percent).round().clamp(0., 100.) as f32;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_secs() as i64);
    let resets = window.resets_at.map(|at| resets_in(at - now));
    let bar = div()
        .w(px(128.))
        .h(px(6.))
        .rounded_full()
        .bg(colors.background_selected)
        .child(div().h_full().w(px(1.28 * left)).rounded_full().bg(colors.primary_solid));
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .child(div().font_weight(FontWeight::MEDIUM).child(window_name(window.minutes)))
                .children(resets.map(|resets| caption(resets, cx).line_height(px(16.)))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(bar)
                .child(caption(format!("{left}% left"), cx).line_height(px(16.)).w(px(64.)).text_right()),
        )
}

impl SettingsDialog {
    /// Saves a change to the AI settings.
    fn change_ai(&mut self, change: impl FnOnce(&mut settings::Ai), cx: &mut Context<Self>) {
        let mut ai = self.settings.ai.clone();
        change(&mut ai);
        self.save(Update { ai: Some(ai), ..Update::default() }, cx);
    }

    /// Changes a provider, and then finds out how it is if `check`.
    fn change_provider(
        &mut self,
        provider: AiProvider,
        check: bool,
        change: impl FnOnce(&mut settings::AiProviderSettings),
        cx: &mut Context<Self>,
    ) {
        self.ai.changed = check.then_some(provider);
        self.change_ai(
            |ai| {
                change(&mut ai.providers[provider]);
                ai.default_provider = ai.preferred();
            },
            cx,
        );
    }

    /// Turns a provider on or off. It asks before it turns one on.
    pub fn switch_ai_provider(&mut self, provider: AiProvider, on: bool, cx: &mut Context<Self>) {
        match on {
            true => cx.emit(SettingsDialogEvent::Ask(AiQuestion::TurnOn(provider))),
            false => self.change_provider(provider, true, |settings| settings.enabled = false, cx),
        }
    }

    /// Does what a question was about, once the user agreed.
    pub fn agree(&mut self, question: &AiQuestion, cx: &mut Context<Self>) {
        match question {
            AiQuestion::TurnOn(provider) => {
                self.change_provider(*provider, true, |settings| settings.enabled = true, cx)
            }
            AiQuestion::Delete(id, _) => {
                self.change_ai(|ai| ai.custom_commands.retain(|command| command.id != *id), cx)
            }
        }
    }

    /// Follows the settings that were saved.
    pub(super) fn follow_ai_settings(&mut self, cx: &mut Context<Self>) {
        let ai = &self.settings.ai;
        if let Some(fields) = &self.ai.fields {
            fields.language.update(cx, |field, cx| field.set_text(ai.translate_language.clone(), cx));
            for provider in AiProvider::ALL {
                let path = ai.providers[provider].command_path.clone().unwrap_or_default();
                fields.paths[provider as usize].update(cx, |field, cx| field.set_text(path, cx));
            }
        }
        if let Some(provider) = self.ai.changed.take() {
            self.check_provider(provider, cx);
        }
    }

    /// Finds out how a provider is. One that is on is started for it.
    fn check_provider(&mut self, provider: AiProvider, cx: &mut Context<Self>) {
        let status = self.ai.ai.read(cx).check(provider);
        let check = cx.spawn(async move |this, cx| {
            let status = status.await.ok();
            this.update(cx, |this, cx| {
                let command = status.as_ref().and_then(|status| status.command.as_ref());
                let hint = command.map_or("Automatic".into(), |command| command.display().to_string());
                if let Some(fields) = &this.ai.fields {
                    fields.paths[provider as usize].update(cx, |field, _| field.set_placeholder(hint));
                }
                let found = &mut this.ai.found[provider as usize];
                *found = Found { status: status.or(found.status.take()), check: None };
                cx.notify();
            })
            .ok();
        });
        self.ai.found[provider as usize].check = Some(check);
        cx.notify();
    }

    fn make_ai_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ai = self.settings.ai.clone();
        let mut events = Vec::new();
        let mut text_field = |text: String, hint: &str, longest, cx: &mut Context<Self>| {
            let field = cx.new(|cx| TextField::new(text, hint.to_owned(), cx).form_field());
            events.push(keep_within(&field, longest, cx));
            field
        };
        let language = text_field(ai.translate_language, "", MAX_AI_LANGUAGE, cx);
        let paths = AiProvider::ALL.map(|provider| {
            let path = ai.providers[provider].command_path.clone().unwrap_or_default();
            text_field(path, "Automatic", MAX_AI_PATH, cx)
        });
        // What was typed is saved once the keyboard leaves the box.
        events.push(cx.on_blur(&language.focus_handle(cx), window, |this, _, cx| this.save_language(cx)));
        for provider in AiProvider::ALL {
            let focus = paths[provider as usize].focus_handle(cx);
            events.push(cx.on_blur(&focus, window, move |this, _, cx| this.save_path(provider, cx)));
        }
        self.ai.fields = Some(Fields { language, paths, _events: events });
        AiProvider::ALL.into_iter().for_each(|provider| self.check_provider(provider, cx));
    }

    fn save_language(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.ai.fields.as_ref().map(|fields| fields.language.clone()) else { return };
        let typed = field.read(cx).text().trim().to_owned();
        let saved = self.settings.ai.translate_language.clone();
        if typed.is_empty() || typed == saved {
            field.update(cx, |field, cx| field.set_text(saved, cx));
        } else {
            self.change_ai(|ai| ai.translate_language = typed, cx);
        }
    }

    fn save_path(&mut self, provider: AiProvider, cx: &mut Context<Self>) {
        let Some(fields) = &self.ai.fields else { return };
        let typed = fields.paths[provider as usize].read(cx).text().trim().to_owned();
        let typed = Some(typed).filter(|typed| !typed.is_empty());
        if typed != self.settings.ai.providers[provider].command_path {
            self.change_provider(provider, true, |settings| settings.command_path = typed, cx);
        }
    }

    pub(super) fn ai_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.ai.fields.is_none() {
            self.make_ai_fields(window, cx);
        }
        let ai = self.settings.ai.clone();
        let enabled = ai.enabled();
        let listed: Vec<_> = AiProvider::ALL.into_iter().filter(|p| self.ai.lists(*p, &ai)).collect();
        let rows: Vec<_> = listed.into_iter().map(|p| self.render_provider(p, &ai, window, cx)).collect();
        let providers = Section::new("Providers")
            .description("Uses the AI tools set up on this computer.")
            .revert(
                "Turn providers off and clear the default",
                cx.listener(|this, _, _, cx| {
                    this.change_ai(|ai| (ai.providers, ai.default_provider) = (Default::default(), None), cx);
                    AiProvider::ALL.into_iter().for_each(|p| this.check_provider(p, cx));
                }),
            )
            .flush_all(rows);
        let mut sections = vec![providers.render(cx)];
        if enabled.len() > 1 {
            sections.push(self.render_default_provider(&ai, cx));
        }
        if !enabled.is_empty() {
            sections.push(self.render_in_editor(&ai, window, cx));
        }
        sections.push(self.render_commands(&ai, cx));
        sections
    }

    /// A list to choose from, in a box that shows what is chosen.
    fn choice<T: Clone + PartialEq + 'static>(
        &self,
        name: &'static str,
        options: Vec<(T, String)>,
        chosen: T,
        choose: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = options.iter().find(|(value, _)| *value == chosen).map(|(_, name)| name.clone());
        let chevron = ui::icon(Icon::ChevronDown, 16, cx.colors().text_subtle).into_any_element();
        let choice = select_box(name, shown.unwrap_or_default(), chevron, cx).on_click(cx.listener(
            move |this, _, window, cx| {
                let entry = |(value, name): &(T, String)| -> Entry {
                    let (this, choose, picked) = (cx.weak_entity(), choose.clone(), value.clone());
                    let choose = move |_: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| choose(this, picked.clone(), cx)).ok();
                    };
                    Item::new(name.clone(), choose).checked(*value == chosen).into()
                };
                let entries = options.iter().map(entry).collect();
                this.open_list(name, entries, window, cx);
            },
        ));
        div().relative().child(choice).children(self.list_of(name))
    }

    fn render_provider(
        &self,
        provider: AiProvider,
        ai: &settings::Ai,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = cx.colors().clone();
        let own = &ai.providers[provider];
        let is_default = ai.default_provider == Some(provider) && ai.enabled().len() > 1;
        let badge = is_default.then(|| {
            div()
                .ml(px(8.))
                .px(px(6.))
                .rounded_full()
                .bg(colors.background_selected)
                .text_size(cx.theme().xxs())
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_subtle)
                .child("Default")
        });
        let name = div()
            .flex()
            .items_center()
            .h(px(21.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(provider.title()))
            .children(badge);
        let on = own.enabled;
        let control = ui::switch(provider.id(), on, cx)
            .control(cx)
            .on_click(cx.listener(move |this, _, _, cx| this.switch_ai_provider(provider, !on, cx)));
        let says = caption(self.ai.describe(provider), cx).line_height(px(16.)).truncate();
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .child(div().min_w_0().child(name).child(says))
            .child(control);
        let phase = self.ai.settled(provider).map(|status| status.phase);
        let wrong = matches!(phase, Some(Phase::NotInstalled | Phase::Failed));
        let options = (own.enabled || wrong).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(colors.border_subtle)
                .children(self.render_options(provider, ai, window, cx))
        });
        div().child(head).children(options)
    }

    /// What can be set for a provider, and what it says about itself.
    fn render_options(
        &self,
        provider: AiProvider,
        ai: &settings::Ai,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let own = &ai.providers[provider];
        let unknown = Status::default();
        let status = self.ai.status(provider).unwrap_or(&unknown);
        let checking = self.ai.settled(provider).is_none();
        let ready = !checking && status.phase == Phase::Ready;

        let version = || Some(format!("{} {}", provider.title(), status.version.as_ref()?));
        let says = status.message.clone().or_else(version).unwrap_or_default();
        let refresh = div().relative().child(
            ui::button(("refresh", provider as usize), "Refresh", ButtonKind::Default, cx)
                .pl(px(28.))
                .when(!checking, |b| {
                    b.control(cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.check_provider(provider, cx)))
                })
                .when(checking, |b| b.opacity(0.5)),
        );
        let ink = cx.colors().text_default;
        let sign = match checking {
            true => ui::spinner(("checking", provider as usize), 14, ink),
            false => ui::icon(Icon::RefreshCw, 14, ink).into_any_element(),
        };
        let refresh = refresh.child(div().absolute().left(px(9.)).top(px(9.)).child(sign));
        let about = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .child(caption(says, cx).line_height(px(20.)).min_w_0())
            .child(refresh.flex_none());
        let mut rows = vec![about];

        if own.enabled && ready && provider != AiProvider::Apple {
            let models = status.models.iter().map(|model| (Some(model.id.clone()), model.label.clone()));
            let mut options: Vec<_> = std::iter::once((None, "Default".to_owned())).chain(models).collect();
            if own.model.is_some() && !options.iter().any(|(id, _)| *id == own.model) {
                options.push((own.model.clone(), own.model.clone().unwrap_or_default()));
            }
            let choose = move |this: &mut Self, model, cx: &mut Context<Self>| {
                this.change_provider(provider, false, |settings| settings.model = model, cx)
            };
            let list = MODEL_LISTS[provider as usize];
            rows.push(stacked("Model", self.choice(list, options, own.model.clone(), choose, cx), cx));
        }
        if own.enabled {
            rows.extend(status.usage.iter().map(|window| render_usage(window, cx)));
        }
        // Only Claude reads the key, and the choice only matters once there is one.
        if provider == AiProvider::Claude && (status.api_key_in_environment || own.ignore_api_key) {
            let on = own.ignore_api_key;
            let control = ui::switch("ignore-api-key", on, cx).control(cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.change_provider(provider, true, |settings| settings.ignore_api_key = !on, cx)
                },
            ));
            let about = "Use your claude.ai plan instead of ANTHROPIC_API_KEY billing.";
            let name = label("Use Claude subscription", Some(about.into()), cx);
            rows.push(div().flex().items_start().justify_between().gap(px(12.)).child(name).child(control));
        }
        if let Some(fields) = self.ai.fields.as_ref().filter(|_| provider != AiProvider::Apple) {
            rows.push(stacked("Command path", field(&fields.paths[provider as usize], None, window, cx), cx));
        }
        rows
    }

    fn render_default_provider(&self, ai: &settings::Ai, cx: &mut Context<Self>) -> AnyElement {
        let options = ai.enabled().into_iter().map(|p| (Some(p), p.title().to_owned())).collect();
        let choose = |this: &mut Self, provider, cx: &mut Context<Self>| {
            this.change_ai(|ai| ai.default_provider = provider, cx)
        };
        let list = self.choice("default-provider", options, ai.preferred(), choose, cx);
        Section::new("Default provider")
            .revert(
                "Clear the default provider",
                cx.listener(|this, _, _, cx| this.change_ai(|ai| ai.default_provider = None, cx)),
            )
            .row(list)
            .render(cx)
    }

    fn render_in_editor(&self, ai: &settings::Ai, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let set = move |on, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.change_ai(|ai| ai.selection_chip = on, cx)).ok();
        };
        let language = self.ai.fields.as_ref().map(|fields| field(&fields.language, None, window, cx));
        Section::new("In the editor")
            .revert(
                "Restore editor AI options",
                cx.listener(|this, _, _, cx| {
                    let usual = settings::Ai::default();
                    this.change_ai(
                        |ai| {
                            ai.selection_chip = usual.selection_chip;
                            ai.translate_language = usual.translate_language;
                        },
                        cx,
                    )
                }),
            )
            .row(switch("Show AI button on selection", None, ai.selection_chip, set, cx))
            .row(stacked("Translate into", div().children(language), cx))
            .render(cx)
    }

    fn render_commands(&self, ai: &settings::Ai, cx: &mut Context<Self>) -> AnyElement {
        let last = ai.custom_commands.len().saturating_sub(1);
        let rows = ai.custom_commands.iter().enumerate().map(|(i, command)| {
            let does = match command.delivery {
                AiDelivery::Replace => "Replaces the selection",
                AiDelivery::InsertBelow => "Adds below",
            };
            let prompt = command.prompt.replace('\n', " ");
            let name = div()
                .flex_1()
                .min_w_0()
                .mr(px(8.))
                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(command.name.clone()))
                .child(caption(format!("{does} · {prompt}"), cx).line_height(px(16.)).truncate());
            let button = |id: &'static str, icon, enabled, cx: &App| {
                ui::icon_button((id, i), icon, 24., 14, enabled, cx).focus_visible(ui::ringed(cx))
            };
            let arrow = |id, icon, to: Option<usize>, cx: &mut Context<Self>| {
                button(id, icon, to.is_some(), cx).when_some(to, |b, to| {
                    b.control(cx).on_click(cx.listener(move |this, _, _, cx| {
                        this.change_ai(|ai| ai.custom_commands.swap(i, to), cx)
                    }))
                })
            };
            let up = arrow("move-up", Icon::ArrowUp, i.checked_sub(1), cx);
            let down = arrow("move-down", Icon::ArrowDown, (i < last).then_some(i + 1), cx);
            let edited = command.clone();
            let edit = button("edit", Icon::Pencil, true, cx).control(cx).on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.emit(SettingsDialogEvent::EditCommand(CommandForm::Edit, edited.clone()));
                },
            ));
            let question = AiQuestion::Delete(command.id.clone(), command.name.clone());
            let delete = button("delete", Icon::Trash2, true, cx).control(cx).on_click(
                cx.listener(move |_, _, _, cx| cx.emit(SettingsDialogEvent::Ask(question.clone()))),
            );
            div()
                .flex()
                .items_start()
                .gap(px(4.))
                .pl(px(16.))
                .pr(px(8.))
                .py(px(10.))
                .child(name)
                .children([up, down, edit, delete])
        });
        let rows: Vec<_> = rows.collect();
        let full = rows.len() >= MAX_AI_COMMANDS;
        let new = ui::button_with_icon("new-command", Icon::Plus, "New command", ButtonKind::Default, cx)
            .when(full, |b| b.opacity(0.5))
            .when(!full, |b| {
                b.control(cx).on_click(cx.listener(|_, _, _, cx| {
                    let command = CommandDialog::blank(AiDelivery::Replace);
                    cx.emit(SettingsDialogEvent::EditCommand(CommandForm::New, command));
                }))
            });
        let limit = full.then(|| {
            caption(format!("You can save up to {MAX_AI_COMMANDS} commands."), cx)
                .mt(px(4.))
                .line_height(px(16.))
        });
        let section = Section::new("Custom commands");
        let section = match ai.enabled().is_empty() {
            true => section.description("Enable an AI provider to run commands."),
            false => section,
        };
        section.flush_all(rows).row(div().child(div().flex().child(new)).children(limit)).render(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_long_a_window_is_and_when_it_starts_again() {
        let names = [None, Some(0), Some(300), Some(10_080), Some(45)].map(window_name);
        assert_eq!(
            names,
            ["Usage window", "Usage window", "5-hour window", "7-day window", "45-minute window"]
        );
        let resets = [-5, 125, 3 * 3600 + 120, 50 * 3600].map(resets_in);
        assert_eq!(
            resets,
            ["Resets in 0 min", "Resets in 2 min", "Resets in 3 hr 2 min", "Resets in 2 d 2 hr"]
        );
    }

    #[test]
    fn says_what_a_provider_gets_before_it_is_turned_on() {
        let (title, access, _) = AiQuestion::TurnOn(AiProvider::Codex).words();
        assert_eq!(title, "Let HackDesk run the codex command signed in on this computer?");
        assert!(access.contains("goes to OpenAI through your own Codex account"), "{access}");
        let (_, access, _) = AiQuestion::TurnOn(AiProvider::Gemini).words();
        assert!(access.contains("goes to Gemini CLI and the model provider it is set up with"), "{access}");
    }
}
