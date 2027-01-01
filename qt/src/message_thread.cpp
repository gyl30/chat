#include "message_thread.hpp"

#include <QDateTime>
#include <QDialog>
#include <QLabel>
#include <QPushButton>
#include <QScrollBar>
#include <QSet>
#include <QTextBrowser>
#include <QVBoxLayout>

#include "chat_widget.hpp"
#include "client_bridge.hpp"
#include "message_composer.hpp"
#include "theme.hpp"

namespace
{
class thread_dialog final : public QDialog
{
   public:
    thread_dialog(chat_widget& chat, client_bridge& client, qint64 room, qint64 anchor)
        : QDialog(&chat), chat_(chat), client_(client), room_(room), anchor_(anchor)
    {
        setWindowTitle(QStringLiteral("群话题"));
        resize(520, 540);
        auto* layout = new QVBoxLayout(this);
        layout->setSpacing(chat_theme::metrics().dialog.spacing);
        layout->addWidget(&older_);
        layout->addWidget(&history_);
        auto* footer = new QHBoxLayout;
        footer->addWidget(&status_, 1);
        auto* reload = new QPushButton(QStringLiteral("刷新"));
        footer->addWidget(reload);
        footer->addWidget(&reply_);
        layout->addLayout(footer);
        frame_dialog(*this);
        history_.setOpenLinks(false);
        history_.setOpenExternalLinks(false);
        reply_.setEnabled(false);
        connect(reload, &QPushButton::clicked, this, &thread_dialog::refresh);
        connect(&older_, &QPushButton::clicked, this, &thread_dialog::load);
        connect(&reply_, &QPushButton::clicked, this, &QDialog::accept);
        connect(&history_, &QTextBrowser::anchorClicked, this, [this](QUrl const& url)
        {
            auto const id = url.path().toLongLong();
            if (displayed_.contains(id) && chat_.composer().can_send())
            {
                selected_ = id;
                accept();
            }
        });
        connect(&client_, &client_bridge::disconnected, this, &QDialog::reject);
        connect(&chat_, &chat_widget::history_discarded, this, [this](qint64 id)
        {
            if (room_ == id)
                reject();
        });
        connect(&client_, &client_bridge::conversation_changed, this, [this](qint64 id, bool removed)
        {
            if (room_ == id && removed)
                reject();
        });
        connect(&client_, &client_bridge::message_updated, this, [this](qint64 id, message_data const& message)
        {
            if (room_ == id && displayed_.contains(message.id))
                refresh();
        });
        load();
    }

    qint64 selected_ = 0;

   private:
    void refresh()
    {
        before_ = 0;
        selected_ = 0;
        displayed_.clear();
        history_.clear();
        reply_.setEnabled(false);
        load();
    }

    void load()
    {
        older_.setEnabled(false);
        status_.setText(QStringLiteral("加载中…"));
        client_.get_thread(room_, anchor_, before_, *this,
                           [this, turn = ++turn_](QList<message_data> messages, bool more, QString error)
                           {
                               if (turn != turn_)
                                   return;
                               older_.setVisible(more || !error.isEmpty());
                               older_.setEnabled(true);
                               older_.setText(error.isEmpty() ? QStringLiteral("加载更早的回复") : QStringLiteral("重试"));
                               if (!error.isEmpty())
                               {
                                   status_.setText(error);
                                   return;
                               }
                               append(messages);
                           });
    }

    void append(QList<message_data> const& messages)
    {
        auto* bar = history_.verticalScrollBar();
        auto const distance = bar->maximum() - bar->value();
        QTextCursor cursor(history_.document());
        auto const can_reply = chat_.composer().can_send();
        for (auto const& message : messages)
        {
            displayed_.insert(message.id);
            auto const time = QDateTime::fromMSecsSinceEpoch(message.timestamp).toString(QStringLiteral("MM-dd HH:mm"));
            auto const action = can_reply ? QStringLiteral(" · <a href=\"reply:%1\">回复</a>").arg(message.id) : QString{};
            cursor.insertHtml(QStringLiteral("<b>%1</b> · %2%3").arg(message.username.toHtmlEscaped(), time, action));
            cursor.insertBlock();
            cursor.insertText(message.caption.isEmpty() ? message.text : message.caption, QTextCharFormat{});
            cursor.insertBlock();
            cursor.insertBlock();
        }
        if (!messages.isEmpty())
            before_ = messages.first().id;
        bar->setValue(bar->maximum() - distance);
        status_.setText(displayed_.isEmpty() ? QStringLiteral("话题已不可见") : QStringLiteral("已加载 %1 条消息").arg(displayed_.size()));
        reply_.setEnabled(can_reply && !displayed_.isEmpty());
    }

    chat_widget& chat_;
    client_bridge& client_;
    qint64 room_, anchor_, before_ = 0;
    quint64 turn_ = 0;
    QSet<qint64> displayed_;
    QPushButton older_{QStringLiteral("加载更早的回复")};
    QTextBrowser history_;
    QLabel status_;
    QPushButton reply_{QStringLiteral("回复原消息")};
};
}

qint64 show_message_thread(chat_widget& chat, client_bridge& client, qint64 room, qint64 anchor)
{
    thread_dialog dialog(chat, client, room, anchor);
    return dialog.exec() == QDialog::Accepted ? (dialog.selected_ ? dialog.selected_ : anchor) : 0;
}
