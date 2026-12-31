#include "message_clipboard.hpp"
#include "message_markdown.hpp"
#include "toast.hpp"

#include <QAbstractScrollArea>
#include <QClipboard>
#include <QGuiApplication>
#include <QTimer>
#include <utility>

void message_clipboard::copy(message_code const& code, toast& feedback, QModelIndex const& index)
{
    auto* clipboard = QGuiApplication::clipboard();
    clipboard->setText(code.text);
    if (clipboard->text() != code.text)
    {
        feedback.show_message(QStringLiteral("无法复制代码，请重试"), toast_kind::kError);
        return;
    }
    for (auto const& item : std::as_const(active_))
    {
        if (item.index == index && item.frame == code.frame)
        {
            item.timer->start();
            return;
        }
    }
    auto* timer = new QTimer(this);
    timer->setSingleShot(true);
    timer->setTimerType(Qt::PreciseTimer);
    connect(timer, &QTimer::timeout, this, [this, timer]
    {
        active_.removeIf([timer](auto const& item) { return item.timer == timer; });
        timer->deleteLater();
        view_.viewport()->update();
    });
    active_.append({index, code.frame, timer});
    timer->start(1500);
    view_.viewport()->update();
}

void message_clipboard::paint(QPainter& painter, message_markdown const& doc, QModelIndex const& index) const
{
    for (auto const& item : active_)
    {
        if (item.index == index)
        {
            doc.draw_copied(painter, item.frame);
        }
    }
}
