//! What the command palette lists for a query. From HackDesk's `plugins/hackdesk.palette/items.ts`.

use crate::{Command, Context, all, get};
use hackdesk_search::fuzzy::{SearchFields, fuzzy_search};

/// The palette's own command, which it does not list.
pub const SHOW_PALETTE: &str = "hackdesk.palette.show";

/// Everyday commands come first while nothing is typed.
const EVERYDAY: [&str; 4] = ["create", "note", "folder", "view"];

/// Commands that show only while searching, under a heading of their own, in this order.
const SEARCHED_ONLY: [(&str, &str); 4] =
    [("account", "Account"), ("settings", "Settings"), ("appearance", "Appearance"), ("theme", "Appearance")];

/// How many commands a search shows, besides those under a heading of their own.
const RESULT_LIMIT: usize = 8;

/// A line of the palette.
#[derive(Clone, Debug)]
pub struct Item {
    pub command: &'static Command,
    pub group: &'static str,
    pub title: String,
}

fn item(group: &'static str, command: &'static Command, context: &Context) -> Item {
    Item { command, group, title: command.label(context).to_owned() }
}

fn search(commands: &[&'static Command], query: &str, context: &Context) -> Vec<&'static Command> {
    let found = fuzzy_search(commands, query, |command| {
        let title = command.label(context);
        // A command is also found by what it is called at other times.
        let primary = if title == command.name() { vec![title] } else { vec![command.name(), title] };
        let mut secondary = vec![command.description.as_str(), command.category.as_str()];
        secondary.extend(command.keywords.iter().map(String::as_str));
        SearchFields { primary, secondary }
    });
    found.into_iter().copied().collect()
}

/// The lines for `query`: every command, everyday ones first, when it is blank.
///
/// `shows` leaves out commands that make no sense now, such as Disconnect without an account.
pub fn items(query: &str, context: &Context, shows: impl Fn(&Command) -> bool) -> Vec<Item> {
    let text = query.trim();
    let searched_only = |c: &Command| SEARCHED_ONLY.iter().any(|(category, _)| *category == c.category);
    let commands: Vec<&'static Command> = all().iter().filter(|c| shows(c)).collect();
    let ordinary: Vec<&'static Command> =
        commands.iter().copied().filter(|c| c.id != SHOW_PALETTE && !searched_only(c)).collect();
    if text.is_empty() {
        let (everyday, others): (Vec<_>, Vec<_>) =
            ordinary.into_iter().partition(|c| EVERYDAY.contains(&c.category.as_str()));
        return everyday.into_iter().chain(others).map(|c| item("Commands", c, context)).collect();
    }
    let mut items: Vec<Item> = search(&ordinary, text, context)
        .into_iter()
        .take(RESULT_LIMIT)
        .map(|c| item("Actions", c, context))
        .collect();
    for (category, group) in SEARCHED_ONLY {
        let commands: Vec<_> = commands.iter().copied().filter(|c| c.category == category).collect();
        items.extend(search(&commands, text, context).into_iter().map(|c| item(group, c, context)));
    }
    let title = format!("Show Finder Results for “{text}”");
    items.push(Item { command: get("search-notes"), group: "Finder", title });
    items
}
