#ifndef CHAT_QT_SRC_NATURAL_ORDER_HPP
#define CHAT_QT_SRC_NATURAL_ORDER_HPP

#include <QCollator>
#include <QLocale>
#include <QString>

inline int natural_compare(QString const& left, QString const& right)
{
    thread_local QCollator const collator = []
    {
        QCollator value(QLocale(QLocale::Chinese, QLocale::China));
        value.setNumericMode(true);
        value.setCaseSensitivity(Qt::CaseInsensitive);
        return value;
    }();
    return collator.compare(left, right);
}

inline bool natural_less(QString const& left, QString const& right) { return natural_compare(left, right) < 0; }

#endif
