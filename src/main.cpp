#include <csignal>
#include <cstddef>
#include <cstdlib>
#include <cstdio>
#include <utility>
#include <string_view>
#include <system_error>
#include <optional>
#include <chrono>
#include <stop_token>

#include <sqlite3.h>
#include <spdlog/spdlog.h>
#include <boost/capy/task.hpp>
#include <boost/http/field.hpp>
#include <boost/http/method.hpp>
#include <boost/http/status.hpp>
#include <boost/corosio/endpoint.hpp>
#include <boost/capy/ex/run_async.hpp>
#include <boost/corosio/io_context.hpp>
#include <boost/corosio/delay.hpp>
#include <boost/http/server/router.hpp>
#include <boost/corosio/signal_set.hpp>

#include "server.hpp"
#include "server_options.hpp"
#include "desktop_updates.hpp"
#include "tls_config.hpp"
#include "database.hpp"
#include "attachment_io.hpp"
#include "exclusive_file_lock.hpp"
#include "s3_objects.hpp"
#include "timestamp.hpp"

namespace
{

constexpr std::string_view kHealthBody = R"({"status":"ok"})";
constexpr std::string_view kNotFoundBody = "not found";

boost::capy::task<void> check_bucket(s3_objects& objects,
                                     bool allow_create,
                                     std::string referenced_object,
                                     std::optional<object_result<bool>>& result)
{
    result = co_await objects.ensure_bucket(allow_create, std::move(referenced_object));
}

boost::capy::task<void> recover_objects(database& db, s3_objects& objects)
{
    auto const cutoff = epoch_milliseconds(std::chrono::system_clock::now() - std::chrono::minutes(1));
    auto const removed = co_await recover_attachment_objects(db, objects, cutoff);
    if (removed < 0)
    {
        spdlog::warn("attachment cleanup remains pending");
    }
    else if (removed > 0)
    {
        spdlog::info("removed {} abandoned attachment objects", removed);
    }
}

boost::capy::task<void> recover_objects_periodically(database& db, s3_objects& objects)
{
    for (;;)
    {
        auto [ec] = co_await boost::corosio::delay(std::chrono::minutes(5));
        if (ec)
        {
            co_return;
        }
        co_await recover_objects(db, objects);
    }
}

boost::http::route_task health_handler(boost::http::route_params& params)
{
    params.status(boost::http::status::ok);
    params.res.set(boost::http::field::content_type, "application/json");

    auto [ec] = co_await params.send(kHealthBody);
    if (ec)
    {
        co_return boost::http::route_error(ec);
    }

    co_return boost::http::route_done;
}

boost::http::route_task not_found_handler(boost::http::route_params& params)
{
    params.status(boost::http::status::not_found);

    auto [ec] = co_await params.send(kNotFoundBody);
    if (ec)
    {
        co_return boost::http::route_error(ec);
    }

    co_return boost::http::route_done;
}

boost::capy::task<int> wait_for_shutdown(boost::corosio::signal_set& signals, chat_server& server, std::stop_source cleanup_stop)
{
    auto [ec, signal_number] = co_await signals.wait();
    cleanup_stop.request_stop();
    if (ec)
    {
        spdlog::error("signal wait failed: {}", ec.message());
        server.stop();
        co_return EXIT_FAILURE;
    }

    spdlog::info("received signal {}, stopping", signal_number);
    server.stop();
    co_return EXIT_SUCCESS;
}

bool prepare_storage(boost::corosio::io_context& io_context, database& storage, s3_objects& objects, s3_settings const& settings)
{
    auto const attachment_storage = storage.inspect_attachment_storage();
    if (!attachment_storage)
    {
        spdlog::error("SQLite attachment startup check failed: {}", attachment_storage.error().message);
        return false;
    }
    std::optional<object_result<bool>> checked;
    boost::capy::run_async(io_context.get_executor())(
        check_bucket(objects, !attachment_storage->required, attachment_storage->referenced_object, checked));
    io_context.run();
    io_context.restart();
    auto const& bucket = *checked;
    if (bucket)
    {
        spdlog::info("Silo bucket {} {} ({})", settings.bucket, *bucket ? "created and ready" : "ready", settings.https ? "HTTPS" : "HTTP");
    }
    else
    {
        if (attachment_storage->required)
        {
            spdlog::error("Silo startup check failed for a database with attachment state, bucket {} (HTTP {}): {}",
                          settings.bucket,
                          bucket.error().status,
                          bucket.error().reason);
            return false;
        }
        spdlog::warn("Silo bucket {} startup check failed (HTTP {}): {}", settings.bucket, bucket.error().status, bucket.error().reason);
    }
    if (auto error = storage.pause_interrupted_uploads(); error)
    {
        spdlog::error("SQLite could not pause interrupted uploads: {}", error.message);
        return false;
    }
    boost::capy::run_async(io_context.get_executor())(recover_objects(storage, objects));
    io_context.run();
    io_context.restart();
    return true;
}

bool register_shutdown_signals(boost::corosio::signal_set& signals)
{
    for (int signal_number : {SIGINT, SIGTERM})
    {
        if (auto const ec = signals.add(signal_number))
        {
            spdlog::error("failed to register signal {}: {}", signal_number, ec.message());
            return false;
        }
    }
    return true;
}

std::expected<std::optional<boost::corosio::tls_context>, std::string> make_tls(server_options const& options)
{
    if (!options.certificate_file)
    {
        return std::optional<boost::corosio::tls_context>{};
    }
    auto context = make_server_tls_context(*options.certificate_file, *options.private_key_file);
    if (!context)
    {
        return std::unexpected(std::move(context.error()));
    }
    return std::optional<boost::corosio::tls_context>(std::move(*context));
}

}

int main(int argc, char* argv[])
{
    if (argc == 2 && std::string_view(argv[1]) == "--sqlite-version")
    {
        std::printf("%s\n%s\n", sqlite3_libversion(), sqlite3_sourceid());
        return EXIT_SUCCESS;
    }
    if (argc == 2 && (std::string_view(argv[1]) == "--help" || std::string_view(argv[1]) == "-h"))
    {
        std::printf("Usage: %s [OPTIONS] <PORT> <MAX_CONNECTIONS> <SQLITE_FILE>\n\n"
                    "Options:\n"
                    "      --bind <BIND>          [default: 0.0.0.0]\n"
                    "      --tls-cert <TLS_CERT>\n"
                    "      --tls-key <TLS_KEY>\n"
                    "  -h, --help                 Print help\n", argv[0]);
        return EXIT_SUCCESS;
    }
    auto const options = read_server_options(argc, argv);
    if (!options)
    {
        spdlog::error("{}", options.error());
        return EXIT_FAILURE;
    }
    auto tls = make_tls(*options);
    if (!tls)
    {
        spdlog::error("TLS configuration failed: {}", tls.error());
        return EXIT_FAILURE;
    }
    auto const lock = exclusive_file_lock::acquire(options->database_path);
    if (!lock)
    {
        spdlog::error("cannot open or exclusively lock SQLite file {}: {}", options->database_path, lock.error().message());
        return EXIT_FAILURE;
    }
    auto storage = database::open(options->database_path);
    if (!storage)
    {
        spdlog::error("SQLite startup failed: {}", storage.error().message);
        return EXIT_FAILURE;
    }
    spdlog::info("SQLite ready");
    s3_objects objects(options->storage);
    boost::corosio::io_context io_context;
    boost::http::router<boost::http::route_params> router;
    router.add(boost::http::method::get, "/health", health_handler);
    if (options->update_directory)
    {
        add_desktop_updates(router, *options->update_directory, options->max_connections);
    }
    router.use(not_found_handler);
    chat_server server(io_context, options->max_connections, std::move(router), **storage, objects, *tls);
    if (auto const ec = server.bind(boost::corosio::endpoint(options->bind, options->port)))
    {
        spdlog::error("bind failed: {}", ec.message());
        return EXIT_FAILURE;
    }
    if (!prepare_storage(io_context, **storage, objects, options->storage))
    {
        return EXIT_FAILURE;
    }

    boost::corosio::signal_set signals(io_context);
    if (!register_shutdown_signals(signals))
    {
        return EXIT_FAILURE;
    }

    spdlog::info("chat server listening on port {} ({}) with {} concurrent TCP connection slots",
                 options->port,
                 *tls ? "TLS" : "plain",
                 options->max_connections);
    server.start();

    auto const executor = io_context.get_executor();
    std::stop_source stop;
    boost::capy::run_async(executor, stop.get_token())(recover_objects_periodically(**storage, objects));
    boost::capy::run_async(executor, [](int) {})(wait_for_shutdown(signals, server, stop));
    io_context.run();
    server.join();
    io_context.restart();
    boost::capy::run_async(executor)(recover_objects(**storage, objects));
    io_context.run();
    spdlog::info("chat server stopped");
    return 0;
}
