#ifndef CHAT_SRC_DESKTOP_UPDATES_HPP
#define CHAT_SRC_DESKTOP_UPDATES_HPP

#include <cstddef>
#include <filesystem>

#include <boost/http/server/router.hpp>

void add_desktop_updates(boost::http::router<boost::http::route_params>& router, std::filesystem::path const& root, std::size_t connections);

#endif
