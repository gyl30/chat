#include "client_bridge.hpp"

#include <QUrl>

quint64 client_bridge::agent_inbox()
{
    auto const request = ++channel_request_;
    client_->agent_inbox(deliver([this, request](auto result) {
        emit agent_inbox_received(request, result ? std::move(*result) : std::vector<chat::agent_entry>{}, error_text(result));
    }));
    return request;
}

quint64 client_bridge::list_bots()
{
    auto const request = ++channel_request_;
    client_->list_bots(deliver([this, request](auto result) {
        emit bots_received(request, result ? std::move(*result) : std::vector<chat::bot_info>{}, error_text(result));
    }));
    return request;
}

quint64 client_bridge::create_bot(QString const& name, QString const& description, bool receive, bool upload)
{
    auto const request = ++channel_request_;
    client_->create_bot(to_utf8(name), to_utf8(description), receive, upload, deliver([this, request](auto result) {
        if (result)
            sync_conversations();
        emit bot_changed(request, result ? from_utf8(result->token) : QString{}, error_text(result));
    }));
    return request;
}

quint64 client_bridge::update_bot(chat::bot_info bot)
{
    auto const request = ++channel_request_;
    client_->update_bot(std::move(bot), bot_result(request));
    return request;
}

quint64 client_bridge::delete_bot(qint64 bot)
{
    auto const request = ++channel_request_;
    client_->delete_bot(bot, bot_result(request));
    return request;
}

quint64 client_bridge::set_bot_avatar(qint64 bot, QByteArray data)
{
    auto const request = ++channel_request_;
    if (data.isEmpty())
        client_->clear_bot_avatar(bot, bot_result(request));
    else
        client_->set_bot_avatar(bot, data.toStdString(), bot_result(request));
    return request;
}

quint64 client_bridge::list_bot_bindings(qint64 bot)
{
    auto const request = ++channel_request_;
    client_->list_bot_bindings(bot, deliver([this, request](auto result)
    {
        emit bot_bindings_received(request, result ? std::move(*result) : chat::bot_bindings{}, error_text(result));
    }));
    return request;
}

quint64 client_bridge::set_bot_binding(qint64 bot, chat::bot_binding binding)
{
    auto const request = ++channel_request_;
    client_->set_bot_binding(bot, std::move(binding), bot_result(request));
    return request;
}

quint64 client_bridge::remove_bot_binding(qint64 bot, qint64 conversation)
{
    auto const request = ++channel_request_;
    client_->remove_bot_binding(bot, conversation, bot_result(request));
    return request;
}

quint64 client_bridge::rotate_bot_token(qint64 bot)
{
    auto const request = ++channel_request_;
    client_->rotate_bot_token(bot, deliver([this, request](auto result) {
        emit bot_changed(request, result ? from_utf8(result->token) : QString{}, error_text(result));
    }));
    return request;
}

quint64 client_bridge::revoke_bot_token(qint64 bot)
{
    auto const request = ++channel_request_;
    client_->revoke_bot_token(bot, deliver([this, request](auto result) { emit bot_changed(request, {}, error_text(result)); }));
    return request;
}

QString client_bridge::publish_url(qint64 conversation) const
{
    QUrl url(session_url_);
    url.setScheme(url.scheme() == QStringLiteral("wss") ? QStringLiteral("https") : QStringLiteral("http"));
    url.setUserInfo({});
    url.setQuery(QString{});
    url.setFragment({});
    url.setPath(QStringLiteral("/api/v1/channels/%1/messages").arg(conversation));
    return url.toString();
}

quint64 client_bridge::list_publish_keys(qint64 conversation)
{
    auto const request = ++channel_request_;
    client_->list_publish_keys(conversation, deliver([this, request](auto result) {
                                   emit publish_keys_received(request, result ? std::move(*result) : chat::publish_keys{},
                                                              error_text(result));
                               }));
    return request;
}

quint64 client_bridge::create_publish_key(qint64 conversation, QString const& name)
{
    auto const request = ++channel_request_;
    client_->create_publish_key(conversation, to_utf8(name), deliver([this, request](auto result) {
                                    emit publish_key_changed(request, result ? from_utf8(*result) : QString{}, error_text(result));
                                }));
    return request;
}

quint64 client_bridge::revoke_publish_key(qint64 conversation, qint64 key)
{
    auto const request = ++channel_request_;
    client_->revoke_publish_key(conversation, key,
                                deliver([this, request](auto result) { emit publish_key_changed(request, {}, error_text(result)); }));
    return request;
}

quint64 client_bridge::list_channels(QString const& query, qint64 before)
{
    auto const request = ++channel_request_;
    client_->list_channels(to_utf8(query), before > 0 ? std::optional<std::int64_t>(before) : std::nullopt,
                           deliver([this, request](auto result) {
                               emit channels_received(request, result ? std::move(*result) : chat::channels_result{}, error_text(result));
                           }));
    return request;
}

quint64 client_bridge::create_channel(QString const& title)
{
    auto const request = ++channel_request_;
    client_->create_channel(to_utf8(title), deliver([this, request](auto result) {
                                if (result)
                                {
                                    sync_conversations();
                                }
                                emit channel_action_finished(request, result.value_or(0), error_text(result));
                            }));
    return request;
}

chat::result_handler<bool> client_bridge::channel_action_result(qint64 opened)
{
    return deliver([this, request = ++channel_request_, opened](auto result) {
        if (result)
        {
            sync_conversations();
        }
        emit channel_action_finished(request, opened, error_text(result));
    });
}

quint64 client_bridge::subscribe_channel(qint64 conversation)
{
    client_->subscribe_channel(conversation, channel_action_result(conversation));
    return channel_request_;
}

quint64 client_bridge::unsubscribe_channel(qint64 conversation)
{
    client_->unsubscribe_channel(conversation, channel_action_result(0));
    return channel_request_;
}

quint64 client_bridge::delete_channel(qint64 conversation)
{
    client_->delete_channel(conversation, channel_action_result(0));
    return channel_request_;
}
