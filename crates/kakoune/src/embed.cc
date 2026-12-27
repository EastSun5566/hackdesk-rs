// What Rust calls. Kakoune edits the text of a session; the application draws it.
//
// A session is a buffer and a client whose user interface only remembers what to show. After a call,
// `kak_tick` lets Kakoune work, and `kak_read` tells what is new. Lines count from 0 and columns are
// bytes. A selection includes the characters at both of its ends.
//
// The way sessions work comes from kakoune-wasm, Copyright (c) 2026 Yukai Huang, MIT license:
// https://github.com/Yukaii/codemirror-kakoune

#include "buffer.hh"
#include "buffer_manager.hh"
#include "buffer_utils.hh"
#include "client.hh"
#include "client_manager.hh"
#include "clock.hh"
#include "command_manager.hh"
#include "context.hh"
#include "display_buffer.hh"
#include "exception.hh"
#include "face_registry.hh"
#include "input_handler.hh"
#include "keys.hh"
#include "line_modification.hh"
#include "parameters_parser.hh"
#include "scope.hh"
#include "selection.hh"
#include "user_interface.hh"
#include "window.hh"

#include <climits>
#include <locale.h>
#if defined(__APPLE__)
#include <xlocale.h>
#endif

// Which text `KakSink::text` gives. The same numbers are in lib.rs.
enum KakText : int
{
    KakMode, KakModeInfo, KakMessage, KakError, KakPrompt, KakPromptText, KakPromptHint,
    KakMenuItem, KakInlineMenuItem, KakInfoTitle, KakInfoLine,
};
enum KakNumber : int { KakPromptCursor, KakMenuSelected, KakSave, KakTopLine };

struct KakSink
{
    void* to;
    // Lines from `line` on are replaced by `text`. The lines are those before any of the changes.
    void (*change)(void* to, int line, int removed, const char* text, int length);
    void (*selection)(void* to, int anchor_line, int anchor_column, int cursor_line, int cursor_column, int main);
    void (*text)(void* to, int what, const char* text, int length);
    void (*number)(void* to, int what, int number);
};

namespace Kakoune
{

// In main.cc, from embed.patch.
void embedded_start();
TimePoint embedded_tick();

namespace
{

// Which characters are letters depends on the locale. The application's own stays as it is.
struct Utf8Locale
{
    Utf8Locale() : m_previous{uselocale(utf8())} {}
    ~Utf8Locale() { uselocale(m_previous); }

private:
    static locale_t utf8()
    {
        static locale_t locale = [] {
            for (auto name : {"C.UTF-8", "UTF-8", "en_US.UTF-8", ""})
                if (locale_t found = newlocale(LC_CTYPE_MASK, name, (locale_t)0))
                    return found;
            return LC_GLOBAL_LOCALE;
        }();
        return locale;
    }

    locale_t m_previous;
};

String plain(const DisplayLine& line)
{
    String text;
    for (auto& atom : line)
        text += atom.content();
    return text;
}

class EmbeddedUI : public UserInterface
{
public:
    EmbeddedUI(DisplayCoord size) : m_size{size} {}

    bool is_ok() const override { return true; }

    void draw(const DisplayBuffer&, DisplayCoord, const Face&, const Face&, ColumnCount) override {}
    void refresh(bool) override {}
    void set_ui_options(const Options&) override {}

    void draw_status(const DisplayLine& prompt, const DisplayLine& content, const ColumnCount,
                     const DisplayLine&, const Face&, StatusStyle style) override
    {
        this->prompt = plain(prompt);
        this->content = plain(content);
        asks = style != StatusStyle::Status;
        auto& atoms = content.atoms();
        face = atoms.empty() ? Face{} : atoms.front().face;
        // A prompt is the text before the cursor, the character under it, and the text after it. At the
        // end of the text there is a space under the cursor, and nothing after it.
        cursor = atoms.empty() ? 0 : (int)atoms.front().content().length();
        if (asks and atoms.size() == 2)
            this->content = atoms.front().content().str();
    }

    void menu_show(ConstArrayView<DisplayLine> items, DisplayCoord, Face, Face, MenuStyle style) override
    {
        menu.clear();
        for (auto& item : items)
            menu.push_back(plain(item));
        inline_menu = style == MenuStyle::Inline;
        selected = -1;
    }
    void menu_select(int item) override { selected = item; }
    void menu_hide() override { menu.clear(); }

    void info_show(const DisplayLine& title, const DisplayLineList& content, DisplayCoord, Face, InfoStyle) override
    {
        info_title = plain(title);
        info.clear();
        for (auto& line : content)
            info.push_back(plain(line));
    }
    void info_hide() override { info.clear(); }

    DisplayCoord dimensions() override { return m_size; }
    void set_on_key(OnKeyCallback callback) override { m_on_key = std::move(callback); }
    void set_on_paste(OnPasteCallback callback) override { m_on_paste = std::move(callback); }

    void key(Key key) { m_on_key(key); }
    void paste(StringView text) { m_on_paste(text); }
    void resize(DisplayCoord size)
    {
        if (size == m_size)
            return;
        m_size = size;
        key(Kakoune::resize(size));
    }

    String prompt, content, info_title;
    Vector<String> menu, info;
    int cursor = 0; // in bytes
    int selected = -1;
    bool asks = false;
    bool inline_menu = false;
    Face face;

private:
    DisplayCoord m_size;
    OnKeyCallback m_on_key;
    OnPasteCallback m_on_paste;
};

struct Session
{
    int id;
    Client* client = nullptr;
    EmbeddedUI* ui = nullptr;
    Buffer* buffer = nullptr;
    size_t seen = 0; // the buffer's timestamp when it was last read
    bool save = false;
};

Vector<UniquePtr<Session>> sessions;

Session* session(int id)
{
    for (auto& session : sessions)
        if (session->id == id)
            return session.get();
    return nullptr;
}

// Runs what an engine call does. No exception may reach Rust; an error is shown like one of a command.
template<typename Run>
void with_session(int id, Run run)
{
    Utf8Locale locale;
    Session* s = session(id);
    if (not s)
        return;
    try
    {
        run(*s, s->client->context());
    }
    catch (cancel&) {}
    catch (runtime_error& error)
    {
        auto& context = s->client->context();
        context.print_status({error.what().str(), context.faces()["Error"]});
    }
}

BufferCoord coord(const Buffer& buffer, int line, int column)
{
    return buffer.clamp({line, column});
}

// Commands about files, buffers, clients and the process belong to the application.
void replace_commands()
{
    auto& commands = CommandManager::instance();
    const ParameterDesc any{{}, ParameterDesc::Flags::IgnoreUnknownSwitches};
    auto define = [&](const char* name, const char* doc, CommandFlags flags, auto run) {
        commands.register_command(name, run, doc, any, flags);
    };
    define("write", "save the note", CommandFlags::None,
           [](const ParametersParser& parser, Context& context, const ShellContext&) {
        if (parser.positional_count() > 0)
            throw runtime_error{"a note is saved where it is"};
        for (auto& session : sessions)
            if (session->client and &session->client->context().buffer() == &context.buffer())
                session->save = true;
    });
    for (auto name : {"write!", "write-all", "write-all-quit", "write-quit", "write-quit!", "quit", "quit!",
                      "kill", "kill!", "edit", "edit!", "buffer", "buffer-next", "buffer-previous",
                      "delete-buffer", "delete-buffer!", "rename-buffer", "arrange-buffers",
                      "change-directory", "daemonize-session", "rename-client", "rename-session", "source"})
        define(name, "not available here", CommandFlags::Hidden,
               [](const ParametersParser&, Context&, const ShellContext&) {
            throw runtime_error{"not available here"};
        });
}

}

}

using namespace Kakoune;

extern "C"
{

// Call once, before anything else.
void kak_start()
{
    Utf8Locale locale;
    embedded_start();
    replace_commands();
    Context context{Context::EmptyContextFlag{}};
    for (auto command : {// The application completes words.
                         "set-option global autocomplete prompt",
                         // Buffers have no file that could change.
                         "set-option global fs_check_timeout 2000000000"})
        CommandManager::instance().execute(command, context);
}

// `text` ends with a line feed. Returns 0 if it fails.
int kak_open(const char* text, int length)
{
    static int last = 0;
    Utf8Locale locale;
    try
    {
        const int id = ++last;
        const DisplayCoord size{24, 1000};
        Buffer* buffer = create_buffer_from_string(format("*note-{}*", id), Buffer::Flags::None, {text, ByteCount{length}});
        auto ui = make_unique_ptr<EmbeddedUI>(size);
        auto session = make_unique_ptr<Session>();
        session->id = id;
        session->buffer = buffer;
        session->seen = buffer->timestamp();
        session->ui = ui.get();
        session->client = ClientManager::instance().create_client(
            std::move(ui), id, format("note-{}", id), {}, {}, buffer->name(), {}, [](int) {});
        if (not session->client)
            return 0;
        sessions.push_back(std::move(session));
        return id;
    }
    catch (runtime_error&)
    {
        return 0;
    }
}

void kak_close(int id)
{
    with_session(id, [](Session& s, Context&) {
        ClientManager::instance().remove_client(*s.client, true, 0);
        ClientManager::instance().ensure_no_client_uses_buffer(*s.buffer);
        BufferManager::instance().delete_buffer(*s.buffer);
        sessions.erase(find_if(sessions, [&](auto& other) { return other.get() == &s; }));
    });
}

// Keys as Kakoune writes them, such as `x<a-s>i<lt>`.
void kak_keys(int id, const char* keys, int length)
{
    with_session(id, [&](Session& s, Context& context) {
        // A message is about the keys before it.
        if (not s.ui->asks)
            context.print_status(DisplayLine{});
        for (Key key : parse_keys({keys, ByteCount{length}}))
            s.ui->key(key);
    });
}

void kak_paste(int id, const char* text, int length)
{
    with_session(id, [&](Session& s, Context&) { s.ui->paste({text, ByteCount{length}}); });
}

// The part of the note in view.
void kak_view(int id, int top, int rows)
{
    with_session(id, [&](Session& s, Context& context) {
        s.ui->resize({std::max(rows, 1), 1000});
        context.window().set_position({coord(*s.buffer, top, 0).line, 0});
    });
}

// Makes a change that the application already has. The end is exclusive.
void kak_replace(int id, int line, int column, int end_line, int end_column, const char* text, int length)
{
    with_session(id, [&](Session& s, Context&) {
        Buffer& buffer = *s.buffer;
        buffer.replace(coord(buffer, line, column), coord(buffer, end_line, end_column), {text, ByteCount{length}});
        buffer.commit_undo_group();
        s.seen = buffer.timestamp();
    });
}

void kak_select(int id, int anchor_line, int anchor_column, int cursor_line, int cursor_column)
{
    with_session(id, [&](Session& s, Context& context) {
        context.selections_write_only() = SelectionList{*s.buffer, Selection{
            coord(*s.buffer, anchor_line, anchor_column), coord(*s.buffer, cursor_line, cursor_column)}};
    });
}

// Does what waits to be done, in all sessions. Returns the milliseconds until it should be called
// again; -1 if nothing waits.
int kak_tick()
{
    Utf8Locale locale;
    try
    {
        const auto next = embedded_tick();
        if (next == TimePoint::max())
            return -1;
        const auto wait = std::chrono::ceil<std::chrono::milliseconds>(next - Clock::now()).count();
        return (int)std::clamp<long long>(wait, 1, INT_MAX);
    }
    catch (runtime_error&)
    {
        return -1;
    }
}

void kak_read(int id, const KakSink* sink)
{
    with_session(id, [&](Session& s, Context& context) {
        auto text = [&](KakText what, StringView text) {
            sink->text(sink->to, what, text.begin(), (int)text.length());
        };
        auto number = [&](KakNumber what, int number) { sink->number(sink->to, what, number); };

        // Such as with `ga`: there is only the note.
        if (&context.buffer() != s.buffer)
            context.change_buffer(*s.buffer);

        Buffer& buffer = *s.buffer;
        for (auto& change : compute_line_modifications(buffer, s.seen))
        {
            String lines;
            for (auto line = change.new_line; line < change.new_line + change.num_added; ++line)
                lines += buffer[line];
            sink->change(sink->to, (int)change.old_line, (int)change.num_removed, lines.begin(), (int)lines.length());
        }
        s.seen = buffer.timestamp();

        auto& selections = context.selections();
        for (size_t i = 0; i < selections.size(); ++i)
        {
            const BufferCoord anchor = selections[i].anchor(), cursor = selections[i].cursor();
            sink->selection(sink->to, (int)anchor.line, (int)anchor.column, (int)cursor.line, (int)cursor.column,
                            i == selections.main_index());
        }

        auto& input = context.input_handler();
        text(KakMode, input.mode_name());
        text(KakModeInfo, plain(input.mode_info().display_line));
        const auto& ui = *s.ui;
        if (ui.asks)
        {
            text(KakPrompt, ui.prompt);
            // An empty prompt shows what it stands for.
            text(ui.face == context.faces()["StatusLineInfo"] ? KakPromptHint : KakPromptText, ui.content);
            number(KakPromptCursor, ui.cursor);
        }
        else if (not ui.content.empty())
            text(ui.face == context.faces()["Error"] ? KakError : KakMessage, ui.content);
        for (auto& item : ui.menu)
            text(ui.inline_menu ? KakInlineMenuItem : KakMenuItem, item);
        if (not ui.menu.empty())
            number(KakMenuSelected, ui.selected);
        if (not ui.info.empty())
        {
            text(KakInfoTitle, ui.info_title);
            for (auto& line : ui.info)
                text(KakInfoLine, line);
        }
        if (std::exchange(s.save, false))
            number(KakSave, 1);
        number(KakTopLine, (int)context.window().position().line);
    });
}

}
