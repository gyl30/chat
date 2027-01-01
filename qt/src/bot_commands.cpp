#include "bot_commands.hpp"

#include <QFile>
#include <QGridLayout>
#include <QPushButton>

bot_commands::bot_commands(QWidget& parent) : QWidget(&parent)
{
    auto* grid = new QGridLayout(this);
    grid->setContentsMargins(10, 5, 10, 5);
    grid->setSpacing(4);
    grid->setColumnStretch(3, 1);
    QFile catalog(QStringLiteral(":/chat/bot_commands.tsv"));
    if (catalog.open(QIODevice::ReadOnly))
    {
        while (!catalog.atEnd())
        {
            auto const fields = QString::fromUtf8(catalog.readLine()).trimmed().split(u'\t');
            if (fields.size() != 3)
                continue;
            auto* button = new QPushButton(fields[0], this);
            button->setToolTip(fields[1]);
            button->setProperty("privateOnly", fields[2] != QStringLiteral("all"));
            button->setFocusPolicy(Qt::NoFocus);
            connect(button, &QPushButton::clicked, this, [this, button] { insert(button->text()); });
            button->hide();
            buttons_.append(button);
        }
    }
    hide();
}

void bot_commands::suggest(QString const& draft, bool direct, bool replying, QStringList const& aliases)
{
    only_ = nullptr;
    auto const slash = draft.indexOf(u'/');
    if (slash < 0 || (slash == 0 && !direct && !replying) ||
        (slash > 0 && (!draft.startsWith(u'@') || draft[slash - 1] != u' ' ||
                       !aliases.contains(draft.mid(1, slash - 2), Qt::CaseInsensitive))))
    {
        hide();
        return;
    }
    prefix_ = draft.left(slash);
    auto const query = draft.mid(slash);
    auto* grid = static_cast<QGridLayout*>(layout());
    int count = 0;
    for (auto* button : buttons_)
    {
        bool const match = (direct || !button->property("privateOnly").toBool()) && button->text().startsWith(query);
        button->setVisible(match);
        if (match)
        {
            grid->addWidget(button, count / 3, count % 3);
            only_ = button;
            ++count;
        }
    }
    if (count != 1)
        only_ = nullptr;
    setVisible(count > 0);
}

bool bot_commands::complete()
{
    if (!only_ || !isVisible())
        return false;
    insert(only_->text());
    return true;
}

void bot_commands::insert(QString const& command)
{
    emit completed(prefix_ + command + u' ');
}
