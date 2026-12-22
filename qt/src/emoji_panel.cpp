#include "emoji_panel.hpp"

#include <QButtonGroup>
#include <QGridLayout>
#include <QHBoxLayout>
#include <QSettings>
#include <QToolButton>
#include <QVBoxLayout>

#include "emoji_segments.hpp"
#include "emoji_text.hpp"
#include "theme.hpp"

namespace
{

struct category
{
    QString icon;
    QString name;
    QStringList emoji;
};

constexpr int kColumns = 8;
constexpr int kRows = 5;
constexpr int kRecentLimit = 16;

QList<category> const& categories()
{
    static QList<category> const value{
        {QStringLiteral("😀"),
         QStringLiteral("表情"),
         {QStringLiteral("😀"), QStringLiteral("😄"), QStringLiteral("😁"), QStringLiteral("😆"), QStringLiteral("😅"), QStringLiteral("😂"),
          QStringLiteral("🤣"), QStringLiteral("😊"), QStringLiteral("🙂"), QStringLiteral("😉"), QStringLiteral("😍"), QStringLiteral("🥰"),
          QStringLiteral("😘"), QStringLiteral("😋"), QStringLiteral("😜"), QStringLiteral("🤪"), QStringLiteral("🤔"), QStringLiteral("🤗"),
          QStringLiteral("🤭"), QStringLiteral("😐"), QStringLiteral("🙄"), QStringLiteral("😏"), QStringLiteral("😴"), QStringLiteral("😮"),
          QStringLiteral("😳"), QStringLiteral("🥺"), QStringLiteral("😢"), QStringLiteral("😭"), QStringLiteral("😤"), QStringLiteral("😡"),
          QStringLiteral("😱"), QStringLiteral("😎"), QStringLiteral("🤓"), QStringLiteral("😇"), QStringLiteral("🥳"), QStringLiteral("😬"),
          QStringLiteral("😌"), QStringLiteral("🤤"), QStringLiteral("😵"), QStringLiteral("🤯"), QStringLiteral("🤒"), QStringLiteral("🤧")}},
        {QStringLiteral("👍"),
         QStringLiteral("手势"),
         {QStringLiteral("👍"), QStringLiteral("👎"), QStringLiteral("👌"), QStringLiteral("✌️"),  QStringLiteral("🤞"), QStringLiteral("🤟"),
          QStringLiteral("🤘"), QStringLiteral("👈"), QStringLiteral("👉"), QStringLiteral("👆"), QStringLiteral("👇"), QStringLiteral("☝️"),
          QStringLiteral("👋"), QStringLiteral("🤚"), QStringLiteral("🖐️"),  QStringLiteral("✋"), QStringLiteral("👏"), QStringLiteral("🙌"),
          QStringLiteral("🙏"), QStringLiteral("🤝"), QStringLiteral("💪"), QStringLiteral("✊"), QStringLiteral("👊"), QStringLiteral("🤛"),
          QStringLiteral("🤜"), QStringLiteral("🫶"), QStringLiteral("✍️"),  QStringLiteral("💅"), QStringLiteral("🤙"), QStringLiteral("🫡")}},
        {QStringLiteral("🐶"),
         QStringLiteral("动物"),
         {QStringLiteral("🐶"), QStringLiteral("🐱"), QStringLiteral("🐭"), QStringLiteral("🐹"), QStringLiteral("🐰"), QStringLiteral("🦊"),
          QStringLiteral("🐻"), QStringLiteral("🐼"), QStringLiteral("🐨"), QStringLiteral("🐯"), QStringLiteral("🦁"), QStringLiteral("🐮"),
          QStringLiteral("🐷"), QStringLiteral("🐸"), QStringLiteral("🐵"), QStringLiteral("🐔"), QStringLiteral("🐧"), QStringLiteral("🐦"),
          QStringLiteral("🦆"), QStringLiteral("🦉"), QStringLiteral("🐺"), QStringLiteral("🐴"), QStringLiteral("🦄"), QStringLiteral("🐝"),
          QStringLiteral("🦋"), QStringLiteral("🐢"), QStringLiteral("🐙"), QStringLiteral("🐬"), QStringLiteral("🐳"), QStringLiteral("🐟")}},
        {QStringLiteral("🍎"),
         QStringLiteral("食物"),
         {QStringLiteral("🍎"), QStringLiteral("🍊"), QStringLiteral("🍋"), QStringLiteral("🍌"), QStringLiteral("🍉"), QStringLiteral("🍇"),
          QStringLiteral("🍓"), QStringLiteral("🍒"), QStringLiteral("🍑"), QStringLiteral("🥭"), QStringLiteral("🍍"), QStringLiteral("🥑"),
          QStringLiteral("🍅"), QStringLiteral("🥕"), QStringLiteral("🌽"), QStringLiteral("🍞"), QStringLiteral("🧀"), QStringLiteral("🍔"),
          QStringLiteral("🍟"), QStringLiteral("🍕"), QStringLiteral("🌭"), QStringLiteral("🍜"), QStringLiteral("🍣"), QStringLiteral("🍰"),
          QStringLiteral("🍩"), QStringLiteral("🍪"), QStringLiteral("🍫"), QStringLiteral("🍦"), QStringLiteral("☕"), QStringLiteral("🍵"),
          QStringLiteral("🍺"), QStringLiteral("🍻"), QStringLiteral("🥂"), QStringLiteral("🍷")}},
        {QStringLiteral("⚽"),
         QStringLiteral("活动"),
         {QStringLiteral("⚽"), QStringLiteral("🏀"), QStringLiteral("🏈"), QStringLiteral("⚾"), QStringLiteral("🎾"), QStringLiteral("🏐"),
          QStringLiteral("🎱"), QStringLiteral("🏓"), QStringLiteral("🏸"), QStringLiteral("🥊"), QStringLiteral("🎯"), QStringLiteral("🎮"),
          QStringLiteral("🎲"), QStringLiteral("🎵"), QStringLiteral("🎤"), QStringLiteral("🎧"), QStringLiteral("🎸"), QStringLiteral("🎹"),
          QStringLiteral("🎬"), QStringLiteral("🎨"), QStringLiteral("🏆"), QStringLiteral("🥇"), QStringLiteral("🎉"), QStringLiteral("🎊"),
          QStringLiteral("🎁"), QStringLiteral("🎂"), QStringLiteral("🚗"), QStringLiteral("✈️"),  QStringLiteral("🚀"), QStringLiteral("⛵")}},
        {QStringLiteral("💡"),
         QStringLiteral("符号"),
         {QStringLiteral("❤️"),  QStringLiteral("🧡"), QStringLiteral("💛"), QStringLiteral("💚"), QStringLiteral("💙"), QStringLiteral("💜"),
          QStringLiteral("🖤"), QStringLiteral("💔"), QStringLiteral("💕"), QStringLiteral("💖"), QStringLiteral("✨"), QStringLiteral("⭐"),
          QStringLiteral("🌟"), QStringLiteral("🔥"), QStringLiteral("💥"), QStringLiteral("💯"), QStringLiteral("✅"), QStringLiteral("❌"),
          QStringLiteral("❓"), QStringLiteral("❗"), QStringLiteral("⚠️"),  QStringLiteral("💡"), QStringLiteral("📌"), QStringLiteral("📎"),
          QStringLiteral("🔔"), QStringLiteral("🔒"), QStringLiteral("🔑"), QStringLiteral("💻"), QStringLiteral("📱"), QStringLiteral("📷")}},
    };
    return value;
}

QString recent_key() { return QStringLiteral("emoji/recent"); }

}

emoji_panel::emoji_panel(QWidget* parent) : QFrame(parent, Qt::Popup)
{
    setObjectName(QStringLiteral("emojiPicker"));
    setAttribute(Qt::WA_DeleteOnClose);
    recent_ = QSettings().value(recent_key()).toStringList();

    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().emoji.margins);
    layout->setSpacing(chat_theme::metrics().emoji.spacing);

    auto font = emoji_input_font(this->font());
    font.setPixelSize(chat_theme::metrics().font.large);
    auto* tab_row = new QHBoxLayout;
    tab_row->setSpacing(chat_theme::metrics().emoji.tab_spacing);
    auto* group = new QButtonGroup(this);
    group->setExclusive(true);
    auto const add_tab = [&](QString const& icon, QString const& name)
    {
        auto* tab = new QToolButton(this);
        tab->setObjectName(QStringLiteral("emojiCategory"));
        tab->setText(icon);
        tab->setAccessibleName(name);
        tab->setToolTip(name);
        tab->setFont(font);
        tab->setCheckable(true);
        tab->setAutoRaise(true);
        tab->setFixedSize(chat_theme::metrics().emoji.button, chat_theme::metrics().emoji.tab_height);
        tab->setCursor(Qt::PointingHandCursor);
        group->addButton(tab, static_cast<int>(tabs_.size()));
        tab_row->addWidget(tab);
        tabs_.push_back(tab);
    };
    add_tab(QStringLiteral("🕘"), QStringLiteral("最近使用"));
    for (auto const& entry : categories())
    {
        add_tab(entry.icon, entry.name);
    }
    tab_row->addStretch();
    layout->addLayout(tab_row);

    grid_host_ = new QWidget(this);
    auto const& sizes = chat_theme::metrics().emoji;
    grid_host_->setFixedSize(kColumns * sizes.button + (kColumns - 1) * sizes.grid_spacing, kRows * sizes.button + (kRows - 1) * sizes.grid_spacing);
    grid_ = new QGridLayout(grid_host_);
    grid_->setContentsMargins(0, 0, 0, 0);
    grid_->setSpacing(sizes.grid_spacing);
    grid_->setAlignment(Qt::AlignTop | Qt::AlignLeft);
    layout->addWidget(grid_host_);

    connect(group, &QButtonGroup::idClicked, this, &emoji_panel::show_category);
    auto const first = recent_.isEmpty() ? 1 : 0;
    tabs_[first]->setChecked(true);
    show_category(first);
}

void emoji_panel::show_category(int index)
{
    while (auto* item = grid_->takeAt(0))
    {
        delete item->widget();
        delete item;
    }
    auto const& list = index == 0 ? recent_ : categories()[index - 1].emoji;
    auto font = emoji_input_font(this->font());
    font.setPixelSize(chat_theme::metrics().font.emoji);
    for (int i = 0; i < list.size() && i < kColumns * kRows; ++i)
    {
        auto* button = new QToolButton(grid_host_);
        button->setObjectName(QStringLiteral("emojiChoice"));
        button->setText(list[i]);
        button->setAccessibleName(list[i]);
        button->setFont(font);
        button->setFixedSize(chat_theme::metrics().emoji.button, chat_theme::metrics().emoji.button);
        button->setAutoRaise(true);
        button->setCursor(Qt::PointingHandCursor);
        connect(button,
                &QToolButton::clicked,
                this,
                [this, text = list[i]]
                {
                    remember(text);
                    emit chosen(text);
                    close();
                });
        grid_->addWidget(button, i / kColumns, i % kColumns);
    }
}

void emoji_panel::remember(QString const& emoji)
{
    recent_.removeAll(emoji);
    recent_.prepend(emoji);
    while (recent_.size() > kRecentLimit)
    {
        recent_.removeLast();
    }
    QSettings().setValue(recent_key(), recent_);
}
