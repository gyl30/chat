#include "group_governance_view.hpp"

#include <chat/invite.hpp>
#include <QClipboard>
#include <QDateTime>
#include <QGuiApplication>
#include <QLabel>
#include <QPushButton>
#include <QSpinBox>
#include <QVBoxLayout>

#include "client_bridge.hpp"
#include "theme.hpp"

namespace
{
QString operation(std::string const& action)
{
    static const QHash<QString, QString> names{{"issue", "生成临时邀请码"},
                                               {"revoke", "撤销临时邀请码"},
                                               {"ban", "封禁成员"},
                                               {"unban", "解除封禁"},
                                               {"accept", "通过入群申请"},
                                               {"reject", "拒绝入群申请"},
                                               {"create_group_invite", "生成长期邀请码"},
                                               {"revoke_group_invite", "撤销长期邀请码"},
                                               {"require_approval", "开启审批"},
                                               {"open_join", "关闭审批"},
                                               {"rename", "修改群名"},
                                               {"description", "修改简介"},
                                               {"announcement", "修改公告"},
                                               {"pin", "置顶消息"},
                                               {"unpin", "取消置顶"},
                                               {"mute_all", "全员禁言"},
                                               {"unmute_all", "解除全员禁言"},
                                               {"mute", "成员禁言"},
                                               {"unmute", "解除禁言"},
                                               {"promote", "设为管理员"},
                                               {"demote", "取消管理员"},
                                               {"transfer", "转让群主"},
                                               {"remove", "移除成员"},
                                               {"leave", "退出群聊"},
                                               {"invite", "邀请成员"}};
    auto const key = QString::fromStdString(action);
    return names.value(key, key);
}

QString date(std::int64_t millis)
{
    return QDateTime::fromMSecsSinceEpoch(millis).toString(QStringLiteral("MM-dd HH:mm"));
}
}

group_governance_view::group_governance_view(client_bridge& client, qint64 group, QWidget* parent)
    : QScrollArea(parent), client_(client), group_(group)
{
    setWidgetResizable(true);
    setFrameShape(QFrame::NoFrame);
    setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    connect(&client_, &client_bridge::group_governance_received, this, [this](qint64 id, chat::group_governance const& data, QString const& error) {
        if (group_ == id && pending_)
        {
            pending_ = false;
            render(data, error);
        }
    });
}

void group_governance_view::submit(chat::group_management request)
{
    if (pending_)
    {
        return;
    }
    pending_ = true;
    if (widget())
    {
        widget()->setEnabled(false);
    }
    request.conversation = group_;
    client_.manage_group(std::move(request));
}

void group_governance_view::refresh(qint64 before)
{
    chat::group_management request;
    request.action = "inspect";
    request.before = before;
    submit(std::move(request));
}

void group_governance_view::render(chat::group_governance const& data, QString const& error)
{
    auto* body = new QWidget;
    auto* layout = new QVBoxLayout(body);
    auto const& sizes = chat_theme::metrics().dialog;
    layout->setContentsMargins(sizes.padding, sizes.padding, sizes.padding, sizes.padding);
    layout->setSpacing(sizes.spacing);
    auto label = [body](QString const& text) {
        auto* value = new QLabel(text, body);
        value->setTextFormat(Qt::PlainText);
        value->setWordWrap(true);
        return value;
    };
    auto heading = [&](QString const& text) {
        auto* value = label(text);
        value->setObjectName(QStringLiteral("groupSectionHeading"));
        layout->addWidget(value);
    };
    auto button = [this, body](QString const& title, auto action) {
        auto* item = new QPushButton(title, body);
        item->setAutoDefault(false);
        connect(item, &QPushButton::clicked, this, action);
        return item;
    };
    if (!error.isEmpty())
    {
        layout->addWidget(label(error));
    }
    heading(QStringLiteral("临时邀请码"));
    layout->addWidget(label(QStringLiteral("有效期 1–720 小时，最多使用 1–10000 次")));
    auto* limits = new QHBoxLayout;
    auto* hours = new QSpinBox(body);
    hours->setRange(1, 720);
    hours->setValue(hours_);
    hours->setSuffix(QStringLiteral(" 小时"));
    limits->addWidget(hours, 1);
    auto* uses = new QSpinBox(body);
    uses->setRange(1, 10000);
    uses->setValue(uses_);
    uses->setSuffix(QStringLiteral(" 次"));
    limits->addWidget(uses, 1);
    limits->addWidget(button(QStringLiteral("生成"), [this, hours, uses] {
        hours_ = hours->value();
        uses_ = uses->value();
        chat::group_management request;
        request.action = "issue";
        request.seconds = hours_ * 3600;
        request.max_uses = uses_;
        submit(std::move(request));
    }));
    layout->addLayout(limits);
    for (auto const& invite : data.invites)
    {
        auto const code = QString::fromStdString(chat::format_invite_token(invite.token));
        auto* row = new QHBoxLayout;
        row->addWidget(label(QStringLiteral("%1 · %2/%3 次\n%4 到期").arg(code).arg(invite.uses).arg(invite.max_uses).arg(date(invite.expires_at))),
                       1);
        row->addWidget(button(QStringLiteral("复制"), [code] { QGuiApplication::clipboard()->setText(code); }));
        row->addWidget(button(QStringLiteral("撤销"), [this, token = invite.token] {
            chat::group_management request;
            request.action = "revoke";
            request.token = token;
            submit(std::move(request));
        }));
        layout->addLayout(row);
    }
    heading(QStringLiteral("封禁名单"));
    if (data.bans.empty())
    {
        layout->addWidget(label(QStringLiteral("暂无封禁成员")));
    }
    for (auto const& ban : data.bans)
    {
        auto* row = new QHBoxLayout;
        row->addWidget(label(QString::fromStdString(ban.username)), 1);
        row->addWidget(button(QStringLiteral("解除封禁"), [this, id = ban.user] {
            chat::group_management request;
            request.action = "unban";
            request.user = id;
            submit(std::move(request));
        }));
        layout->addLayout(row);
    }
    if (data.next)
    {
        layout->addWidget(button(QStringLiteral("下一页"), [this, id = *data.next] { refresh(id); }));
    }
    layout->addWidget(button(QStringLiteral("刷新并返回首页"), [this] { refresh(); }));
    heading(QStringLiteral("最近 50 条操作"));
    for (auto const& e : data.events)
    {
        auto text = QStringLiteral("%1  #%2  %3").arg(date(e.created_at)).arg(e.actor).arg(operation(e.action));
        if (e.target)
        {
            text += QStringLiteral("  #%1").arg(e.target);
        }
        layout->addWidget(label(text));
    }
    layout->addStretch();
    setWidget(body);
}
