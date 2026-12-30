#include <cstdio>
#include <iostream>
#include <mutex>
#include <string>

#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>

#include <chat/client.hpp>

namespace
{
void print(QJsonObject value)
{
    static std::mutex mutex;
    std::lock_guard lock(mutex);
    std::cout << QJsonDocument(value).toJson(QJsonDocument::Compact).toStdString() << std::endl;
}

QJsonObject to_json(chat::message const& value)
{
    QJsonObject result{{"id", qint64{value.id}},
                       {"text", QString::fromStdString(value.text)},
                       {"name", QString::fromStdString(value.nickname)},
                       {"deleted", value.deleted},
                       {"reactions", static_cast<qint64>(value.reactions.size())}};
    if (value.reply)
    {
        result["quote"] = QString::fromStdString(value.reply->text);
        result["quote_deleted"] = value.reply->deleted;
    }
    if (value.poll)
    {
        result["poll"] = QJsonArray{qint64{value.poll->revision}, qint64{value.poll->selection}};
    }
    return result;
}

QJsonObject to_json(chat::error const& error)
{
    return {{"kind", static_cast<int>(error.kind)}, {"code", error.code}, {"error", QString::fromStdString(error.message)}};
}

template <class T, class TWrite>
auto report(QString event, TWrite write)
{
    return [event, write](std::expected<T, chat::error> result)
    {
        auto value = result ? QJsonObject{} : to_json(result.error());
        if constexpr (!std::is_void_v<T>)
        {
            if (result)
            {
                value = write(*result);
            }
        }
        value["event"] = event;
        print(value);
    };
}

auto page(QString tag)
{
    return report<chat::messages_result>("page",
                                         [tag](chat::messages_result const& value)
                                         {
                                             QJsonArray messages;
                                             for (auto const& item : value.messages)
                                             {
                                                 messages.append(to_json(item));
                                             }
                                             QJsonObject positions;
                                             for (auto const& item : value.read_positions)
                                             {
                                                 positions[QString::number(item.user)] = qint64{item.message};
                                             }
                                             return QJsonObject{{"tag", tag},
                                                                {"local", value.local},
                                                                {"reset", value.reset},
                                                                {"has_more", value.has_more},
                                                                {"has_newer", value.has_newer},
                                                                {"first_unread", qint64{value.first_unread.value_or(0)}},
                                                                {"positions", positions},
                                                                {"messages", messages}};
                                         });
}

QJsonObject to_json(chat::conversation_update const& update)
{
    QJsonArray conversations;
    for (auto const& item : update.conversations)
    {
        conversations.append(QJsonObject{{"id", qint64{item.id}},
                                         {"name", QString::fromStdString(item.username)},
                                         {"last", qint64{item.last.id}},
                                         {"text", QString::fromStdString(item.last.text)},
                                         {"unread", static_cast<qint64>(item.unread)},
                                         {"mention", item.unread_mention},
                                         {"pinned", item.pinned_message ? QString::fromStdString(item.pinned_message->nickname) : QString{}},
                                         {"hidden", item.hidden},
                                         {"activity", qint64{item.activity}},
                                         {"clock_delta", qint64{item.clock_delta}}});
    }
    QJsonArray removed;
    for (auto id : update.removed)
    {
        removed.append(qint64{id});
    }
    QJsonArray people;
    for (auto const& item : update.people)
    {
        people.append(QString::fromStdString(item.nickname));
    }
    QJsonArray folders;
    for (auto const& item : update.folders.value_or(std::vector<chat::conversation_folder>{}))
    {
        folders.append(QString::fromStdString(item.name));
    }
    return {{"user", qint64{update.user}},
            {"complete", update.complete},
            {"synced", update.folders.has_value()},
            {"folders", folders},
            {"people", people},
            {"removed", removed},
            {"conversations", conversations}};
}
}

int main(int, char** argv)
{
    chat::client sdk(
        {
            .connected = [] { print({{"event", "connected"}}); },
            .disconnected = [] { print({{"event", "disconnected"}}); },
            .login_revoked = [] { print({{"event", "revoked"}}); },
            .error_reported =
                [](chat::error const& error)
            {
                auto value = to_json(error);
                value["event"] = "error";
                print(value);
            },
            .message_received = [](chat::message value) { print({{"event", "message"}, {"message", to_json(value)}}); },
            .conversations_changed = report<chat::conversation_update>("list", [](auto const& update) { return to_json(update); }),
        },
        argv[1]);
    std::string line;
    while (std::getline(std::cin, line))
    {
        auto const input = QJsonDocument::fromJson(QByteArray::fromStdString(line)).object();
        auto const op = input["op"].toString();
        auto const text = [&](char const* key) { return input[key].toString().toStdString(); };
        auto const number = [&](char const* key) { return input[key].toInteger(); };
        auto const tag = input["tag"].toString();
        auto const authenticated =
            report<chat::authentication_result>("login", [](auto const& value) { return QJsonObject{{"user", qint64{value.user}}}; });
        if (op == "connect")
        {
            sdk.connect(text("url"));
        }
        else if (op == "login")
        {
            sdk.authenticate(text("username"), "pass", {}, {}, authenticated);
        }
        else if (op == "resume")
        {
            sdk.resume_session(text("username"), authenticated);
        }
        else if (op == "saved")
        {
            sdk.open_saved_login(
                text("url"), text("username"), report<std::int64_t>("saved", [](auto user) { return QJsonObject{{"user", qint64{user}}}; }));
        }
        else if (op == "logout")
        {
            sdk.logout_session(report<bool>("logout", [](bool) { return QJsonObject{}; }));
        }
        else if (op == "close")
        {
            sdk.close(input["keep"].toBool());
        }
        else if (op == "sync")
        {
            sdk.sync_conversations();
        }
        else if (op == "open")
        {
            sdk.open_messages({.conversation = number("conversation"), .message = number("message"), .unread = input["unread"].toBool()}, page(tag));
        }
        else if (op == "refresh")
        {
            sdk.refresh_messages(number("conversation"), number("after"), page(tag));
        }
        else if (op == "older")
        {
            sdk.get_older_messages(number("conversation"), number("before"), page(tag));
        }
        else if (op == "read")
        {
            sdk.mark_read(number("conversation"),
                          number("message"),
                          report<std::int64_t>("read", [](auto message) { return QJsonObject{{"message", qint64{message}}}; }));
        }
        else if (op == "clear")
        {
            sdk.clear_history(number("conversation"),
                              number("through"),
                              report<std::int64_t>("clear", [](auto through) { return QJsonObject{{"through", qint64{through}}}; }));
        }
        else if (op == "vote")
        {
            sdk.vote_poll(number("conversation"),
                          number("message"),
                          number("choices"),
                          report<chat::poll_state>("vote", [](auto const&) { return QJsonObject{}; }));
        }
        else if (op == "send")
        {
            sdk.send_message({.conversation = number("conversation"), .text = text("text"), .client_id = number("client")},
                             report<void>("queued", 0));
        }
        else if (op == "draft")
        {
            sdk.save_draft(number("user"), {number("conversation"), 1, 0, text("text")}, report<void>("draft", 0));
        }
        else if (op == "stored")
        {
            sdk.load_drafts(number("user"),
                            report<std::vector<chat::compose_draft>>("drafts",
                                                                     [](auto const& values)
                                                                     {
                                                                         QJsonArray texts;
                                                                         for (auto const& value : values)
                                                                         {
                                                                             texts.append(QString::fromStdString(value.text));
                                                                         }
                                                                         return QJsonObject{{"texts", texts}};
                                                                     }));
            sdk.get_pending_texts(report<std::vector<chat::pending_text>>("texts",
                                                                          [](auto const& values)
                                                                          {
                                                                              QJsonArray texts;
                                                                              for (auto const& value : values)
                                                                              {
                                                                                  texts.append(QString::fromStdString(value.text));
                                                                              }
                                                                              return QJsonObject{{"texts", texts}};
                                                                          }));
        }
    }
}
