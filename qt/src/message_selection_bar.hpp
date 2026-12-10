#ifndef CHAT_QT_SRC_MESSAGE_SELECTION_BAR_HPP
#define CHAT_QT_SRC_MESSAGE_SELECTION_BAR_HPP

#include <QList>
#include <QModelIndexList>
#include <QPersistentModelIndex>
#include <QWidget>

class QLabel;
class QMenu;
class QToolButton;
class message_list_view;
class message_model;
class reading_navigator;

class message_selection_bar final : public QWidget
{
    Q_OBJECT

   public:
    message_selection_bar(message_list_view& view, message_model& messages, reading_navigator& reading, QWidget* parent);

    bool selecting() const;
    void set_selecting(bool enabled);
    void set_connection_available(bool available);
    QModelIndexList selected() const;
    void add_actions(QMenu& menu) const;
    QToolButton* copy_button() const { return copy_; }
    QToolButton* forward_button() const { return forward_; }

   signals:
    void selecting_changed(bool enabled);
    void forward_requested(QList<QPersistentModelIndex> rows);
    void retract_requested(QList<QPersistentModelIndex> rows);

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    QToolButton* add_button(QString const& name, QString const& text, QString const& icon, bool danger = false);
    void update();
    void copy_selected();
    QList<QPersistentModelIndex> selected_rows() const;

    message_list_view& view_;
    message_model& messages_;
    reading_navigator& reading_;
    bool connection_available_ = true;
    QLabel* count_ = nullptr;
    QToolButton* retract_ = nullptr;
    QToolButton* copy_ = nullptr;
    QToolButton* forward_ = nullptr;
};

#endif
