#include "client_bridge.hpp"

quint64 client_bridge::list_channels(QString const& query, qint64 before)
{
    auto const request = ++channel_request_;
    client_->list_channels(to_utf8(query),
                           before > 0 ? std::optional<std::int64_t>(before) : std::nullopt,
                           deliver([this, request](auto result)
                                   { emit channels_received(request, result ? std::move(*result) : chat::channels_result{}, error_text(result)); }));
    return request;
}

quint64 client_bridge::create_channel(QString const& title)
{
    auto const request = ++channel_request_;
    client_->create_channel(to_utf8(title),
                            deliver(
                                [this, request](auto result)
                                {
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
    return deliver(
        [this, request = ++channel_request_, opened](auto result)
        {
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
