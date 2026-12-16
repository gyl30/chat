#ifndef CHAT_QT_SRC_LIST_SEARCH_HPP
#define CHAT_QT_SRC_LIST_SEARCH_HPP

#include <functional>

#include <QModelIndex>
#include <QObject>

class QAbstractItemView;
class QLineEdit;

class list_search final : public QObject
{
   public:
    list_search(QLineEdit& field, QAbstractItemView& view, std::function<QModelIndex()> first, std::function<void(QModelIndex const&)> activate);

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    QLineEdit& field_;
    QAbstractItemView& view_;
    std::function<QModelIndex()> first_;
    std::function<void(QModelIndex const&)> activate_;
};

#endif
