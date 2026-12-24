#ifndef CHAT_QT_SRC_MESSAGE_TEXT_HPP
#define CHAT_QT_SRC_MESSAGE_TEXT_HPP

#include <memory>

#include <QFont>
#include <QList>
#include <QString>
#include <QTextLayout>

#include "message_data.hpp"

class message_markdown;

struct message_text_source
{
    QString text;
    QString body;
    bool markdown = false;
    bool card = false;
    bool links = false;
    QList<mention_data> mentions;
};

struct message_text
{
    message_text();
    ~message_text();
    message_text(message_text const&) = delete;
    message_text& operator=(message_text const&) = delete;

    QTextLayout plain;
    std::unique_ptr<message_markdown> markdown;
    int width = 1;
    int height = 0;
    int prefix_height = 0;
};

std::shared_ptr<message_text> shape_message_text(message_text_source const& source, QFont const& font, int width);

#endif
