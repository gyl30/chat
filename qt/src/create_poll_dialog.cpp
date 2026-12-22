#include "create_poll_dialog.hpp"
#include <chat/message.hpp>
#include "chat_widget.hpp"
#include "message_composer.hpp"
#include "reading_navigator.hpp"
#include "client_bridge.hpp"
#include "icons.hpp"
#include "setting_row.hpp"
#include "theme_manager.hpp"
#include "theme.hpp"
#include "toast.hpp"
#include "toggle_switch.hpp"
#include <QButtonGroup>
#include <QDialog>
#include <QLabel>
#include <QLineEdit>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPlainTextEdit>
#include <QPainter>
#include <QPushButton>
#include <QRadioButton>
#include <QScrollArea>
#include <QScrollBar>
#include <QStyle>
#include <QToolButton>
#include <QVBoxLayout>
#include <algorithm>
#include <functional>

namespace
{
constexpr int kWarnQuestion = 80;
constexpr int kWarnOption = 25;
constexpr int kWarnExplanation = 60;

QPixmap add_badge()
{
    auto const size = chat_theme::metrics().poll.add_badge;
    QPixmap badge(QSize(size, size) * 2);
    badge.setDevicePixelRatio(2);
    badge.fill(Qt::transparent);
    QPainter painter(&badge);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    painter.setBrush(themed("accent"));
    painter.drawEllipse(QRectF(0, 0, size, size));
    painter.setPen(QPen(themed("on_accent"), 2, Qt::SolidLine, Qt::RoundCap));
    painter.drawLine(QPointF(size / 2., 6), QPointF(size / 2., size - 6));
    painter.drawLine(QPointF(6, size / 2.), QPointF(size - 6, size / 2.));
    return badge;
}

qsizetype text_length(QString const& text) { return text.trimmed().toUcs4().size(); }

QString remaining_text(qsizetype limit, qsizetype length, qsizetype warn)
{
    auto const left = limit - length;
    if (left >= warn)
    {
        return {};
    }
    return left >= 0 ? QString::number(left) : QChar(0x2212) + QString::number(-left);
}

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
    option_handle(QWidget* row, QVBoxLayout* list, std::function<void()> changed) : QLabel(row), row_(row), list_(list), changed_(std::move(changed))
    {
        setObjectName("pollHandle");
        setCursor(Qt::SizeVerCursor);
        setFixedSize(chat_theme::metrics().poll.handle, chat_theme::metrics().poll.handle);
        setAlignment(Qt::AlignCenter);
        setToolTip(QStringLiteral("拖动调整顺序"));
    }

   private:
    void mouseMoveEvent(QMouseEvent* e) override
    {
        if (e->buttons() & Qt::LeftButton)
        {
            auto y = list_->parentWidget()->mapFromGlobal(e->globalPosition().toPoint()).y();
            auto* row = row_;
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
    QWidget* row_;
    QVBoxLayout* list_;
    std::function<void()> changed_;
};

class poll_form final : public QDialog
{
   public:
    poll_form(client_bridge& client, chat_widget& chat, qint64 room) : QDialog(&chat), client_(client), chat_(chat), room_(room), answers_(this)
    {
        setObjectName("pollForm");
        setWindowTitle(QStringLiteral("发起投票"));
        build_form();
        trim_options();
        connect_inputs();
        connect_session();
        question_->setFocus();
        resize(chat_theme::metrics().dialog.narrow_width, list_dialog_height(chat));
    }

    void reject() override
    {
        if (may_close())
        {
            QDialog::reject();
        }
    }

   private:
    QLabel* add_section(QString text)
    {
        auto* line = new QHBoxLayout;
        line->setContentsMargins(chat_theme::metrics().poll.question_margins);
        auto* label = new QLabel(text);
        label->setObjectName("pollSection");
        line->addWidget(label, 1);
        auto* warning = new QLabel;
        warning->setObjectName("pollWarning");
        line->addWidget(warning);
        form_->addLayout(line);
        return warning;
    }

    QLabel* add_divider(QString text = {})
    {
        auto* band = new QLabel(text);
        band->setObjectName("pollDivider");
        band->setWordWrap(true);
        band->setProperty("empty", text.isEmpty());
        form_->addWidget(band);
        return band;
    }

    QPlainTextEdit* add_editor(QString name, QString placeholder, bool underline)
    {
        auto* edit = new QPlainTextEdit;
        edit->setObjectName(name);
        edit->setProperty("underline", underline);
        edit->setPlaceholderText(placeholder);
        edit->setTabChangesFocus(true);
        edit->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        edit->setFrameShape(QFrame::NoFrame);
        edit->document()->setDocumentMargin(2);
        auto grow = [edit]
        {
            auto const line = edit->fontMetrics().lineSpacing();
            auto const content = static_cast<int>(edit->document()->size().height()) * line + 12;
            auto const padding = chat_theme::metrics().poll.edit_padding;
            edit->setFixedHeight(std::clamp(content, line + padding, line * 4 + padding));
        };
        connect(edit, &QPlainTextEdit::textChanged, edit, grow);
        grow();
        auto* line = new QHBoxLayout;
        line->setContentsMargins(chat_theme::metrics().poll.option_margins);
        line->addWidget(edit);
        form_->addLayout(line);
        return edit;
    }

    void build_form()
    {
        auto* outer = new QVBoxLayout(this);
        outer->setContentsMargins(chat_theme::metrics().poll.form_margins);
        outer->setSpacing(0);
        frame_dialog(*this);
        scroll_ = new QScrollArea;
        scroll_->setObjectName("pollScroll");
        scroll_->setWidgetResizable(true);
        scroll_->setFrameShape(QFrame::NoFrame);
        scroll_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        panel_ = new QWidget;
        panel_->setObjectName("pollPanel");
        form_ = new QVBoxLayout(panel_);
        form_->setContentsMargins(0, 0, 0, 0);
        form_->setSpacing(0);
        form_->setAlignment(Qt::AlignTop);
        scroll_->setWidget(panel_);
        outer->addWidget(scroll_, 1);
        question_warning_ = add_section(QStringLiteral("问题"));
        question_ = add_editor("pollQuestion", QStringLiteral("请输入问题"), false);
        form_->addSpacing(chat_theme::metrics().poll.section_gap);
        add_divider();
        add_section(QStringLiteral("投票选项"));
        options_ = new QWidget;
        options_->setObjectName("pollOptions");
        form_->addWidget(options_);
        rows_ = new QVBoxLayout(options_);
        rows_->setContentsMargins(0, 0, 0, 0);
        rows_->setSpacing(0);
        remaining_ = add_divider(QStringLiteral(" "));
        add_section(QStringLiteral("设置"));
        auto add_setting = [this](QStringView icon, QColor tile, QString title, QString about, char const* name)
        {
            auto* row = new setting_row(icon, tile, title, about);
            row->toggle().setObjectName(name);
            form_->addWidget(row);
            return &row->toggle();
        };
        show_voters_ = add_setting(
            u"eye", themed("tile_blue"), QStringLiteral("显示投票人"), QStringLiteral("在每个选项上显示投票人的名字。"), "pollShowVoters");
        multiple_ = add_setting(
            u"list-checks", themed("tile_orange"), QStringLiteral("允许多选"), QStringLiteral("投票人可以选择多个选项。"), "pollMultiple");
        quiz_ = add_setting(
            u"circle-check", themed("tile_green"), QStringLiteral("设置正确答案"), QStringLiteral("标记一个正确选项，投票后不能更改。"), "pollQuiz");
        solution_ = new QWidget;
        auto* solution_column = new QVBoxLayout(solution_);
        solution_column->setContentsMargins(0, 0, 0, 0);
        solution_column->setSpacing(0);
        auto* outer_form = std::exchange(form_, solution_column);
        form_->addSpacing(chat_theme::metrics().poll.setting_gap);
        add_divider();
        explanation_warning_ = add_section(QStringLiteral("解析"));
        explanation_ = add_editor("pollExplanation", QStringLiteral("添加说明（可选）"), true);
        form_->addSpacing(chat_theme::metrics().poll.setting_gap);
        add_divider(QStringLiteral("选错答案的用户会看到这段说明，适合用于讲解。"));
        form_ = outer_form;
        form_->addWidget(solution_);
        form_->addStretch();
        feedback_ = new QLabel;
        feedback_->setWordWrap(true);
        feedback_->setObjectName("pollFeedback");
        feedback_->setContentsMargins(chat_theme::metrics().poll.feedback_margins);
        feedback_->hide();
        outer->addWidget(feedback_);
        auto* footer = new QWidget;
        footer->setObjectName("pollFooter");
        footer->setAttribute(Qt::WA_StyledBackground);
        auto* actions = new QHBoxLayout(footer);
        actions->setContentsMargins(chat_theme::metrics().poll.actions_margins);
        actions->setSpacing(chat_theme::metrics().poll.actions_spacing);
        actions->addStretch();
        auto make_button = [footer, actions](QString text, char const* name)
        {
            auto* button = new QPushButton(text, footer);
            button->setObjectName(name);
            button->setProperty("dialogFooterButton", true);
            button->setAutoDefault(false);
            button->setCursor(Qt::PointingHandCursor);
            actions->addWidget(button);
            return button;
        };
        cancel_ = make_button(QStringLiteral("取消"), "pollCancel");
        ok_ = make_button(QStringLiteral("创建"), "pollSubmit");
        outer->addWidget(footer);
        toast_ = new toast(*this);
    }

    QLineEdit* option_field(int index) const { return rows_->itemAt(index)->widget()->findChild<QLineEdit*>(); }

    QString read_input(QStringList& labels, chat::poll_settings& settings) const
    {
        settings.anonymous = !show_voters_->isChecked();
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
            return QStringLiteral("请输入问题。");
        }
        if (static_cast<std::size_t>(q.toUcs4().size()) > chat::kMaxPollQuestionLength)
        {
            return QStringLiteral("问题最多 %1 个字。").arg(chat::kMaxPollQuestionLength);
        }
        if (too_long)
        {
            return QStringLiteral("每个选项最多 %1 个字。").arg(chat::kMaxPollOptionLength);
        }
        if (static_cast<std::size_t>(labels.size()) < chat::kMinPollOptions)
        {
            return QStringLiteral("请至少填写两个选项。");
        }
        if (duplicate)
        {
            return QStringLiteral("选项不能重复。");
        }
        if (quiz_->isChecked() && !settings.correct)
        {
            return QStringLiteral("请选择正确答案。");
        }
        if (quiz_->isChecked() && static_cast<std::size_t>(text_length(explanation_->toPlainText())) > chat::kMaxPollExplanationLength)
        {
            return QStringLiteral("解析最多 %1 个字。").arg(chat::kMaxPollExplanationLength);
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
        QWidget::setTabOrder(previous, show_voters_);
    }

    void refresh()
    {
        QStringList labels;
        chat::poll_settings settings;
        read_input(labels, settings);
        ok_->setEnabled(membership_verified_ && available_ && !sending_);
        ok_->setText(request_id_ && !sending_ ? QStringLiteral("重试创建") : QStringLiteral("创建"));
        panel_->setEnabled(!request_id_);
        cancel_->setEnabled(!sending_);
        QString state;
        if (sending_)
        {
            state = QStringLiteral("正在创建投票…");
        }
        else if (request_id_)
        {
            state = ok_->isEnabled() ? QStringLiteral("创建结果尚未确认，可重试原请求") : QStringLiteral("创建结果尚未确认，恢复发送权限后可重试");
        }
        else if (!membership_verified_ || !available_)
        {
            state = QStringLiteral("当前无法发起投票，已保留输入");
        }
        feedback_->setText(state);
        feedback_->setVisible(!state.isEmpty());
        auto const left = static_cast<int>(chat::kMaxPollOptions) - static_cast<int>(labels.size());
        remaining_->setText(left > 0 ? QStringLiteral("你还可以添加 %1 个选项。").arg(left) : QStringLiteral("已达到选项数量上限。"));
        question_warning_->setText(remaining_text(chat::kMaxPollQuestionLength, text_length(question_->toPlainText()), kWarnQuestion));
        question_warning_->setProperty("over", text_length(question_->toPlainText()) > static_cast<qsizetype>(chat::kMaxPollQuestionLength));
        explanation_warning_->setText(remaining_text(chat::kMaxPollExplanationLength, text_length(explanation_->toPlainText()), kWarnExplanation));
        explanation_warning_->setProperty("over", text_length(explanation_->toPlainText()) > static_cast<qsizetype>(chat::kMaxPollExplanationLength));
        for (auto* label : {question_warning_, explanation_warning_})
        {
            label->style()->unpolish(label);
            label->style()->polish(label);
        }
        solution_->setVisible(quiz_->isChecked());
        for (int i = 0; i < rows_->count(); ++i)
        {
            auto* row = rows_->itemAt(i)->widget();
            auto* field = row->findChild<QLineEdit*>();
            auto const filled = !field->text().trimmed().isEmpty();
            auto const quiz = quiz_->isChecked();
            auto* correct = row->findChild<QRadioButton*>();
            auto* handle = row->findChild<QLabel*>("pollHandle");
            auto const choosing = quiz && filled;
            correct->setVisible(choosing);
            handle->setVisible(!choosing);
            handle->setPixmap(filled ? svg_icon(u"menu", themed("text_muted"), {20, 20}).pixmap(20, 20) : add_badge());
            handle->setCursor(filled ? Qt::SizeVerCursor : Qt::ArrowCursor);
            correct->setEnabled(filled);
            row->findChild<QToolButton*>("pollRemove")->setVisible(filled);
            auto* warning = row->findChild<QLabel*>("pollWarning");
            warning->setText(remaining_text(chat::kMaxPollOptionLength, text_length(field->text()), kWarnOption));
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
        edited();
    }

    void edited() { refresh(); }

    void show_problem(QString const& problem, QStringList const& labels)
    {
        toast_->show_message(problem, toast_kind::kError);
        QWidget* target = question_;
        if (!question_->toPlainText().trimmed().isEmpty() &&
            text_length(question_->toPlainText()) <= static_cast<qsizetype>(chat::kMaxPollQuestionLength))
        {
            target = labels.size() < static_cast<qsizetype>(chat::kMinPollOptions)    ? option_field(std::min<int>(labels.size(), rows_->count() - 1))
                     : quiz_->isChecked() && problem.contains(QStringLiteral("解析")) ? static_cast<QWidget*>(explanation_)
                                                                                      : options_;
        }
        scroll_->ensureWidgetVisible(target);
        if (target != options_)
        {
            target->setFocus();
        }
    }

    void add_option()
    {
        auto* row = new QWidget(options_);
        auto* inset = new QHBoxLayout(row);
        inset->setContentsMargins(chat_theme::metrics().poll.solution_margins);
        auto* body = new QWidget(row);
        body->setObjectName("pollOptionRow");
        body->setAttribute(Qt::WA_StyledBackground);
        inset->addWidget(body);
        auto* line = new QHBoxLayout(body);
        line->setContentsMargins(chat_theme::metrics().poll.solution_line_margins);
        line->setSpacing(chat_theme::metrics().poll.solution_line_spacing);
        auto* handle = new option_handle(row, rows_, [this] { refresh_tab_order(); });
        line->addWidget(handle);
        auto* correct = new QRadioButton(body);
        correct->setObjectName("pollCorrect");
        correct->setFixedWidth(chat_theme::metrics().poll.correct_width);
        correct->setToolTip(QStringLiteral("设为正确答案"));
        correct->setAccessibleName(QStringLiteral("设为正确答案"));
        answers_.addButton(correct);
        line->addWidget(correct);
        auto* edit = new option_edit;
        edit->setObjectName("pollOption");
        edit->setPlaceholderText(QStringLiteral("添加一个选项…"));
        edit->setFrame(false);
        line->addWidget(edit, 1);
        auto* warning = new QLabel;
        warning->setObjectName("pollWarning");
        line->addWidget(warning);
        auto* remove = new QToolButton;
        remove->setObjectName("pollRemove");
        remove->setAccessibleName(QStringLiteral("删除选项"));
        remove->setToolTip(QStringLiteral("删除选项"));
        remove->setIcon(svg_icon(u"close", themed("text_secondary"), {16, 16}));
        remove->setIconSize({chat_theme::metrics().poll.remove_icon, chat_theme::metrics().poll.remove_icon});
        remove->setAutoRaise(true);
        line->addWidget(remove);
        rows_->addWidget(row);
        connect(edit, &QLineEdit::textChanged, this, [this] { trim_options(); });
        connect(correct, &QRadioButton::toggled, this, [this] { edited(); });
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
        if (!membership_verified_ || !available_ || sending_ || chat_.active_conversation() != room_)
        {
            return;
        }
        if (auto const problem = read_input(labels, settings); !problem.isEmpty())
        {
            show_problem(problem, labels);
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
        feedback_->show();
    }

    void connect_inputs()
    {
        connect(quiz_,
                &QAbstractButton::toggled,
                this,
                [this](bool on)
                {
                    if (on)
                    {
                        multiple_->setChecked(false);
                    }
                    edited();
                });
        connect(multiple_,
                &QAbstractButton::toggled,
                this,
                [this](bool on)
                {
                    if (on)
                    {
                        quiz_->setChecked(false);
                    }
                    edited();
                });
        connect(question_, &QPlainTextEdit::textChanged, this, [this] { edited(); });
        connect(explanation_, &QPlainTextEdit::textChanged, this, [this] { edited(); });
        connect(cancel_, &QPushButton::clicked, this, &QDialog::reject);
        connect(ok_, &QPushButton::clicked, this, [this] { submit(); });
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
    QScrollArea* scroll_ = nullptr;
    QWidget* panel_ = nullptr;
    QWidget* solution_ = nullptr;
    QVBoxLayout* form_ = nullptr;
    QVBoxLayout* rows_ = nullptr;
    QWidget* options_ = nullptr;
    QPlainTextEdit* question_ = nullptr;
    QPlainTextEdit* explanation_ = nullptr;
    toggle_switch* show_voters_ = nullptr;
    toggle_switch* multiple_ = nullptr;
    toggle_switch* quiz_ = nullptr;
    QLabel* question_warning_ = nullptr;
    QLabel* explanation_warning_ = nullptr;
    QLabel* remaining_ = nullptr;
    QLabel* feedback_ = nullptr;
    toast* toast_ = nullptr;
    QPushButton* cancel_ = nullptr;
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
