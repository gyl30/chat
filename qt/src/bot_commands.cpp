#include "bot_commands.hpp"

#include <QFile>
#include <QBoxLayout>
#include <QPushButton>
#include <QRegularExpression>
#include <algorithm>

bot_commands::bot_commands(QWidget& parent) : QWidget(&parent)
{
    setObjectName(QStringLiteral("botCommands"));
    setAttribute(Qt::WA_StyledBackground);
    auto* rows = new QVBoxLayout(this);
    rows->setContentsMargins(10, 5, 10, 5);
    rows->setSpacing(4);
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
            button->setProperty("scope", fields[2]);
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
    if (slash < 0 || (slash == 0 && !direct && !replying))
    {
        hide();
        return;
    }
    static QRegularExpression const separator(QStringLiteral("[ ,，、:：]"));
    static QRegularExpression const single(QStringLiteral("^@[A-Za-z0-9_]+ $"));
    prefix_ = draft.left(slash);
    auto const words = prefix_.split(separator, Qt::SkipEmptyParts);
    auto const known = [&](QString const& word)
    { return word.startsWith(u'@') && aliases.contains(word.mid(1), Qt::CaseInsensitive); };
    if (slash > 0 && (direct || !prefix_.startsWith(u'@') || !prefix_.endsWith(u' ') || !std::ranges::all_of(words, known)))
    {
        hide();
        return;
    }
    auto const single_target = single.match(prefix_).hasMatch();
    auto const query = draft.mid(slash);
    auto* rows = static_cast<QVBoxLayout*>(layout());
    int count = 0;
    for (auto* button : buttons_)
    {
        auto const scope = button->property("scope").toString();
        bool const allowed = scope == u"all" || (direct && scope == u"private") || (single_target && scope == u"group") ||
                             (words.size() > 1 && scope == u"multi");
        bool const match = allowed && button->text().startsWith(query);
        button->setVisible(match);
        if (match)
        {
            auto const line = count / 3;
            if (line == rows->count())
            {
                auto* row = new QHBoxLayout;
                row->setAlignment(Qt::AlignLeft);
                row->setSpacing(4);
                rows->addLayout(row);
            }
            auto* row = static_cast<QHBoxLayout*>(rows->itemAt(line)->layout());
            if (row->indexOf(button) != count % 3)
                row->insertWidget(count % 3, button);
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
