#ifndef CHAT_QT_SRC_MESSAGE_MARKDOWN_HPP
#define CHAT_QT_SRC_MESSAGE_MARKDOWN_HPP

#include "message_data.hpp"
#include <QTextDocument>

struct message_code
{
    int frame = -1;
    QString text;
    bool operator==(message_code const&) const = default;
};

class message_markdown final : public QTextDocument
{
   public:
    message_markdown(QString const& source, QFont const& font, int width, QList<mention_data> const& mentions);
    void draw_quote_guides(QPainter& painter) const;
    void draw_copied(QPainter& painter, int frame) const;
    message_code code_at(QPointF point) const;
    message_code code_for_link(QUrl const& url) const;

   protected:
    QVariant loadResource(int type, QUrl const& name) override;

   private:
    void format_code_blocks(QString const& source);
};

#endif
