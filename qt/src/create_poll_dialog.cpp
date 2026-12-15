#include "create_poll_dialog.hpp"
#include <chat/message.hpp>
#include "chat_widget.hpp"
#include "message_composer.hpp"
#include "reading_navigator.hpp"
#include "client_bridge.hpp"
#include "theme.hpp"
#include <QButtonGroup>
#include <QCheckBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QLabel>
#include <QLineEdit>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QRadioButton>
#include <QScrollArea>
#include <QToolButton>
#include <QVBoxLayout>
#include <algorithm>
#include <functional>

namespace
{
class option_edit final : public QLineEdit
{
   protected:
    void keyPressEvent(QKeyEvent* event) override
    {
        if (event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter)
        {
            emit returnPressed();
            event->accept();
            return;
        }
        QLineEdit::keyPressEvent(event);
    }
};

class option_handle final : public QLabel
{
   public:
    option_handle(QWidget* row, QVBoxLayout* list, std::function<void()> changed)
        : QLabel(QStringLiteral("≡"), row), list_(list), changed_(std::move(changed))
    {
        setObjectName("pollHandle");
        setCursor(Qt::OpenHandCursor);
        setToolTip(QStringLiteral("拖动调整选项顺序"));
        setMargin(5);
    }

   private:
    void mouseMoveEvent(QMouseEvent* e) override
    {
        if (e->buttons() & Qt::LeftButton)
        {
            auto y = list_->parentWidget()->mapFromGlobal(e->globalPosition().toPoint()).y();
            auto* row = parentWidget();
            if (row->findChild<QLineEdit*>()->text().trimmed().isEmpty())
            {
                return;
            }
            int from = list_->indexOf(row);
            for (int i = 0; i < list_->count(); ++i)
            {
                if (list_->itemAt(i)->widget()->findChild<QLineEdit*>()->text().trimmed().isEmpty())
                {
                    continue;
                }
                auto rect = list_->itemAt(i)->geometry();
                if ((i < from && y <= rect.center().y()) || (i > from && y >= rect.center().y() && y <= rect.bottom()))
                {
                    list_->removeWidget(row);
                    list_->insertWidget(i, row);
                    changed_();
                    break;
                }
            }
        }
    }
    QVBoxLayout* list_;
    std::function<void()> changed_;
};

class poll_form final : public QDialog
{
   public:
    poll_form(client_bridge& client, chat_widget& chat, qint64 room) : QDialog(&chat), client_(client), chat_(chat), room_(room), answers_(this)
    {
        setObjectName("pollForm");
        setWindowTitle(QStringLiteral("发起群投票"));
        build_form();
        trim_options();
        connect_inputs();
        connect_session();
        question_->setFocus();
        resize(440, 570);
    }

    void reject() override
    {
        if (may_close())
        {
            QDialog::reject();
        }
    }

   private:
    void add_title(QString text)
    {
        auto* label = new QLabel(text);
        auto font = label->font();
        font.setBold(true);
        label->setFont(font);
        form_->addWidget(label);
    }

    QPlainTextEdit* add_editor(QString name, QString placeholder)
    {
        auto* edit = new QPlainTextEdit;
        edit->setObjectName(name);
        edit->setPlaceholderText(placeholder);
        edit->setTabChangesFocus(true);
        edit->setFixedHeight(edit->fontMetrics().height() * 2 + 16);
        form_->addWidget(edit);
        return edit;
    }

    QCheckBox* add_toggle(QString text, QString name)
    {
        auto* box = new QCheckBox(text);
        box->setObjectName(name);
        form_->addWidget(box);
        return box;
    }

    void build_form()
    {
        auto* outer = new QVBoxLayout(this);
        frame_dialog(*this);
        auto* scroll = new QScrollArea;
        scroll->setWidgetResizable(true);
        panel_ = new QWidget;
        form_ = new QVBoxLayout(panel_);
        form_->setAlignment(Qt::AlignTop);
        scroll->setWidget(panel_);
        outer->addWidget(scroll, 1);
        add_title(QStringLiteral("投票问题"));
        question_ = add_editor("pollQuestion", QStringLiteral("提出问题"));
        add_title(QStringLiteral("选项"));
        options_ = new QWidget;
        form_->addWidget(options_);
        rows_ = new QVBoxLayout(options_);
        rows_->setContentsMargins(0, 0, 0, 0);
        remaining_ = new QLabel;
        form_->addWidget(remaining_);
        add_title(QStringLiteral("设置"));
        anonymous_ = add_toggle(QStringLiteral("匿名投票"), "pollAnonymous");
        anonymous_->setChecked(true);
        multiple_ = add_toggle(QStringLiteral("允许多选"), "pollMultiple");
        quiz_ = add_toggle(QStringLiteral("问答模式"), "pollQuiz");
        explanation_ = add_editor("pollExplanation", QStringLiteral("答案解析（选填，最多 %1 个字符）").arg(chat::kMaxPollExplanationLength));
        feedback_ = new QLabel;
        feedback_->setWordWrap(true);
        feedback_->setObjectName("pollFeedback");
        outer->addWidget(feedback_);
        buttons_ = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
        ok_ = buttons_->button(QDialogButtonBox::Ok);
        ok_->setText(QStringLiteral("创建"));
        ok_->setObjectName("pollSubmit");
        ok_->setProperty("primary", true);
        ok_->setAutoDefault(false);
        buttons_->button(QDialogButtonBox::Cancel)->setText(QStringLiteral("取消"));
        outer->addWidget(buttons_);
    }

    QLineEdit* option_field(int index) const { return rows_->itemAt(index)->widget()->findChild<QLineEdit*>(); }

    QString read_input(QStringList& labels, chat::poll_settings& settings) const
    {
        settings.anonymous = anonymous_->isChecked();
        settings.multiple = multiple_->isChecked();
        bool duplicate = false, too_long = false;
        for (int i = 0; i < rows_->count(); ++i)
        {
            auto* row = rows_->itemAt(i)->widget();
            auto label = row->findChild<QLineEdit*>()->text().trimmed();
            if (label.isEmpty())
            {
                continue;
            }
            duplicate |= labels.contains(label);
            too_long |= static_cast<std::size_t>(label.toUcs4().size()) > chat::kMaxPollOptionLength;
            labels.append(label);
            if (quiz_->isChecked() && row->findChild<QRadioButton*>()->isChecked())
            {
                settings.correct = labels.size();
            }
        }
        if (quiz_->isChecked())
        {
            settings.explanation = explanation_->toPlainText().trimmed().toStdString();
        }
        auto q = question_->toPlainText().trimmed();
        if (q.isEmpty())
        {
            return QStringLiteral("请输入投票问题");
        }
        if (static_cast<std::size_t>(q.toUcs4().size()) > chat::kMaxPollQuestionLength)
        {
            return QStringLiteral("问题最多可写 %1 个字符").arg(chat::kMaxPollQuestionLength);
        }
        if (duplicate)
        {
            return QStringLiteral("选项不能重复");
        }
        if (too_long)
        {
            return QStringLiteral("每个选项最多可写 %1 个字符").arg(chat::kMaxPollOptionLength);
        }
        if (static_cast<std::size_t>(labels.size()) < chat::kMinPollOptions)
        {
            return QStringLiteral("至少填写两个选项");
        }
        if (quiz_->isChecked() && !settings.correct)
        {
            return QStringLiteral("请选择正确答案");
        }
        if (quiz_->isChecked() && static_cast<std::size_t>(explanation_->toPlainText().trimmed().toUcs4().size()) > chat::kMaxPollExplanationLength)
        {
            return QStringLiteral("解析最多可写 %1 个字符").arg(chat::kMaxPollExplanationLength);
        }
        return QString{};
    }

    void refresh_tab_order()
    {
        QWidget* previous = question_;
        for (int i = 0; i < rows_->count(); ++i)
        {
            auto* field = option_field(i);
            QWidget::setTabOrder(previous, field);
            previous = field;
        }
        QWidget::setTabOrder(previous, anonymous_);
    }

    void refresh()
    {
        QStringList labels;
        chat::poll_settings settings;
        auto error = read_input(labels, settings);
        feedback_->setText(error);
        ok_->setEnabled(membership_verified_ && available_ && !sending_ && error.isEmpty());
        ok_->setText(request_id_ && !sending_ ? QStringLiteral("重试创建") : QStringLiteral("创建"));
        panel_->setEnabled(!request_id_);
        buttons_->button(QDialogButtonBox::Cancel)->setEnabled(!sending_);
        if (sending_)
        {
            feedback_->setText(QStringLiteral("正在创建投票…"));
        }
        else if (request_id_)
        {
            feedback_->setText(ok_->isEnabled() ? QStringLiteral("创建结果尚未确认，可重试原请求")
                                                : QStringLiteral("创建结果尚未确认，恢复发送权限后可重试"));
        }
        else if (!membership_verified_ || !available_)
        {
            feedback_->setText(QStringLiteral("当前无法发起投票，已保留输入"));
        }
        else if (error.isEmpty())
        {
            feedback_->setText(QStringLiteral("问题还可输入 %1 字")
                                   .arg(static_cast<qsizetype>(chat::kMaxPollQuestionLength) - question_->toPlainText().trimmed().toUcs4().size()));
        }
        remaining_->setText(QStringLiteral("还可添加 %1 个选项").arg(static_cast<int>(chat::kMaxPollOptions) - labels.size()));
        remaining_->setVisible(labels.size() < static_cast<int>(chat::kMaxPollOptions));
        explanation_->setVisible(quiz_->isChecked());
        for (int i = 0; i < rows_->count(); ++i)
        {
            auto* row = rows_->itemAt(i)->widget();
            row->findChild<QRadioButton*>()->setVisible(quiz_->isChecked() && !row->findChild<QLineEdit*>()->text().trimmed().isEmpty());
            row->findChild<QToolButton*>()->setEnabled(rows_->count() > 1);
        }
    }

    void trim_options()
    {
        while (rows_->count() > 1)
        {
            auto* last = rows_->itemAt(rows_->count() - 1)->widget();
            auto* before = option_field(rows_->count() - 2);
            if (!last->findChild<QLineEdit*>()->text().trimmed().isEmpty() || !before->text().trimmed().isEmpty())
            {
                break;
            }
            if (last->isAncestorOf(focusWidget()))
            {
                before->setFocus();
            }
            rows_->removeWidget(last);
            last->hide();
            last->setParent(nullptr);
            last->deleteLater();
        }
        if (rows_->count() < static_cast<int>(chat::kMaxPollOptions) &&
            (!rows_->count() || !option_field(rows_->count() - 1)->text().trimmed().isEmpty()))
        {
            add_option();
        }
        refresh_tab_order();
        refresh();
    }

    void add_option()
    {
        auto* row = new QWidget(options_);
        auto* line = new QHBoxLayout(row);
        line->setContentsMargins(0, 0, 0, 0);
        auto* correct = new QRadioButton;
        correct->setToolTip(QStringLiteral("设为正确答案"));
        answers_.addButton(correct);
        line->addWidget(correct);
        auto* edit = new option_edit;
        edit->setObjectName("pollOption");
        edit->setPlaceholderText(QStringLiteral("填写选项"));
        line->addWidget(edit, 1);
        auto* remove = new QToolButton;
        remove->setObjectName("pollRemove");
        remove->setText(QStringLiteral("×"));
        remove->setToolTip(QStringLiteral("移除选项"));
        line->addWidget(remove);
        line->addWidget(new option_handle(row, rows_, [this] { refresh_tab_order(); }));
        rows_->addWidget(row);
        connect(edit, &QLineEdit::textChanged, this, [this] { trim_options(); });
        connect(correct, &QRadioButton::toggled, this, [this] { refresh(); });
        connect(remove,
                &QToolButton::clicked,
                this,
                [this, row]
                {
                    int i = rows_->indexOf(row);
                    rows_->removeWidget(row);
                    row->hide();
                    row->deleteLater();
                    trim_options();
                    option_field(std::min(i, rows_->count() - 1))->setFocus();
                });
        connect(edit,
                &QLineEdit::returnPressed,
                this,
                [this, row]
                {
                    auto next = rows_->indexOf(row) + 1;
                    if (next < rows_->count())
                    {
                        option_field(next)->setFocus();
                    }
                    else
                    {
                        ok_->setFocus();
                    }
                });
    }

    bool may_close()
    {
        if (request_id_)
        {
            return !sending_ &&
                   confirm_action(
                       this, QStringLiteral("关闭投票表单"), QStringLiteral("这次创建尚未确认，投票可能已经发送。"), QStringLiteral("关闭"));
        }
        QStringList labels;
        chat::poll_settings settings;
        read_input(labels, settings);
        return ((question_->toPlainText().isEmpty() && labels.isEmpty() && explanation_->toPlainText().isEmpty()) ||
                confirm_action(this, QStringLiteral("放弃投票草稿"), QStringLiteral("关闭后将丢弃已填写的问题和选项。"), QStringLiteral("放弃")));
    }

    void submit()
    {
        QStringList labels;
        chat::poll_settings settings;
        if (!membership_verified_ || !available_ || sending_ || !read_input(labels, settings).isEmpty() || chat_.active_conversation() != room_)
        {
            return;
        }
        if (!request_id_)
        {
            request_id_ = chat::client::new_client_id();
        }
        sending_ = true;
        refresh();
        client_.create_poll(room_, request_id_, question_->toPlainText().trimmed(), labels, std::move(settings));
    }

    void finish_creation(qint64 request, QString error, bool refused)
    {
        if (request != request_id_)
        {
            return;
        }
        if (error.isEmpty())
        {
            if (chat_.active_conversation() == room_)
            {
                chat_.reading().return_to_latest();
            }
            accept();
            return;
        }
        sending_ = false;
        if (refused)
        {
            request_id_ = 0;
        }
        refresh();
        feedback_->setText(refused ? error : QStringLiteral("%1。创建结果尚未确认，可重试原请求。").arg(error));
    }

    void connect_inputs()
    {
        connect(quiz_,
                &QCheckBox::toggled,
                this,
                [this](bool on)
                {
                    if (on)
                    {
                        multiple_->setChecked(false);
                    }
                    refresh();
                });
        connect(multiple_,
                &QCheckBox::toggled,
                this,
                [this](bool on)
                {
                    if (on)
                    {
                        quiz_->setChecked(false);
                    }
                    refresh();
                });
        connect(question_, &QPlainTextEdit::textChanged, this, [this] { refresh(); });
        connect(explanation_, &QPlainTextEdit::textChanged, this, [this] { refresh(); });
        connect(buttons_, &QDialogButtonBox::rejected, this, &QDialog::reject);
        connect(buttons_, &QDialogButtonBox::accepted, this, [this] { submit(); });
    }

    void connect_session()
    {
        connect(&client_,
                &client_bridge::poll_created,
                this,
                [this](qint64 request, QString error, bool refused) { finish_creation(request, std::move(error), refused); });
        connect(&client_,
                &client_bridge::disconnected,
                this,
                [this]
                {
                    membership_verified_ = available_ = sending_ = false;
                    refresh();
                });
        connect(&client_,
                &client_bridge::members_received,
                this,
                [this](qint64 current, const QList<member_data>& members, const QString& error)
                {
                    if (current == room_ && !membership_verified_ && error.isEmpty())
                    {
                        membership_verified_ = std::ranges::find(members, chat_.self_user(), &member_data::id) != members.end();
                        if (!membership_verified_)
                        {
                            done(QDialog::Rejected);
                            return;
                        }
                        refresh();
                    }
                });
        connect(&chat_.composer(),
                &message_composer::poll_availability_changed,
                this,
                [this](qint64 current, bool allowed)
                {
                    if (current != room_)
                    {
                        done(QDialog::Rejected);
                        return;
                    }
                    if (available_ != allowed)
                    {
                        available_ = allowed;
                        refresh();
                    }
                });
        connect(&chat_,
                &chat_widget::conversation_selected,
                this,
                [this](qint64 selected, bool)
                {
                    if (selected != room_)
                    {
                        done(QDialog::Rejected);
                    }
                });
    }

    client_bridge& client_;
    chat_widget& chat_;
    qint64 room_;
    QButtonGroup answers_;
    QWidget* panel_ = nullptr;
    QVBoxLayout* form_ = nullptr;
    QVBoxLayout* rows_ = nullptr;
    QWidget* options_ = nullptr;
    QPlainTextEdit* question_ = nullptr;
    QPlainTextEdit* explanation_ = nullptr;
    QCheckBox* anonymous_ = nullptr;
    QCheckBox* multiple_ = nullptr;
    QCheckBox* quiz_ = nullptr;
    QLabel* remaining_ = nullptr;
    QLabel* feedback_ = nullptr;
    QDialogButtonBox* buttons_ = nullptr;
    QPushButton* ok_ = nullptr;
    qint64 request_id_ = 0;
    bool sending_ = false;
    bool available_ = true;
    bool membership_verified_ = true;
};
}

void compose_poll(client_bridge& client, chat_widget& chat, qint64 room)
{
    poll_form dialog(client, chat, room);
    dialog.exec();
}
