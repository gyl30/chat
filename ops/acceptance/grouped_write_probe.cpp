#include "database.hpp"

#include <sqlite3.h>
#include <boost/capy/ex/run_async.hpp>
#include <boost/corosio/io_context.hpp>

#include <algorithm>
#include <atomic>
#include <cassert>
#include <chrono>
#include <filesystem>
#include <functional>
#include <iostream>
#include <latch>
#include <string>
#include <thread>
#include <vector>

namespace
{

using write_result = std::expected<void, sqlite_error>;
using write_job = std::function<write_result(sqlite_database&)>;

struct commit_observer
{
    std::atomic_int commits{};
    std::atomic_int resumed{};
    std::atomic_int resumed_before_commit{};
    std::atomic_bool refuse{};

    static int on_commit(void* context)
    {
        auto& self = *static_cast<commit_observer*>(context);
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
        ++self.commits;
        self.resumed_before_commit += self.resumed;
        return self.refuse ? 1 : 0;
    }
};

write_result checked(sqlite_error error)
{
    if (error)
    {
        return std::unexpected(std::move(error));
    }
    return {};
}

write_job insert(int id)
{
    return [id](sqlite_database& db) { return checked(db.exec("INSERT INTO items(id) VALUES(?1)", id)); };
}

write_job insert_pair(int first, int second)
{
    return [=](sqlite_database& db) -> write_result
    {
        auto transaction = sqlite_transaction::begin_immediate(db);
        assert(transaction);
        for (int const id : {first, second})
        {
            if (auto error = db.exec("INSERT INTO items(id) VALUES(?1)", id); error)
            {
                return std::unexpected(error);
            }
        }
        return checked(transaction->commit());
    };
}

class writer_fixture
{
   public:
    explicit writer_fixture(std::string const& path)
        : storage_(database::open(path).value()), reader_(sqlite_database::open(path, sqlite_database::open_mode::kReadOnly).value())
    {
        run({[this](sqlite_database& db)
             {
                 sqlite3_commit_hook(db.native_handle(), commit_observer::on_commit, &observer_);
                 return checked(db.exec("CREATE TABLE items(id INTEGER PRIMARY KEY, parent INTEGER REFERENCES items(id) DEFERRABLE INITIALLY DEFERRED)"));
             }});
    }

    std::vector<int> run(std::vector<write_job> const& jobs)
    {
        observer_.commits = 0;
        observer_.resumed = 0;
        observer_.resumed_before_commit = 0;
        std::vector<int> codes(jobs.size(), -1);
        std::latch occupied(1);
        std::latch queued(1);
        boost::capy::run_async(io_context_.get_executor())(occupy(occupied, queued));
        io_context_.poll();
        occupied.wait();
        for (std::size_t index = 0; index < jobs.size(); ++index)
        {
            boost::capy::run_async(io_context_.get_executor())(write(jobs[index], codes[index]));
        }
        io_context_.poll();
        queued.count_down();
        io_context_.run();
        io_context_.restart();
        assert(observer_.resumed == static_cast<int>(jobs.size()));
        return codes;
    }

    int refused_while_busy(int writers, int rounds)
    {
        int refused = 0;
        for (int writer = 0; writer < writers; ++writer)
        {
            boost::capy::run_async(io_context_.get_executor())(write_repeatedly(rounds, refused));
        }
        io_context_.run();
        io_context_.restart();
        return refused;
    }

    std::vector<std::int64_t> stored()
    {
        return query_rows(reader_, "SELECT id FROM items ORDER BY id", [](sqlite_statement const& row) { return row.column_int64(0); }).value();
    }

    commit_observer& observer() { return observer_; }

   private:
    boost::capy::task<void> occupy(std::latch& occupied, std::latch& queued)
    {
        auto const result = co_await storage_->run(
            [&](sqlite_database&) -> write_result
            {
                occupied.count_down();
                queued.wait();
                return {};
            });
        assert(result);
    }

    boost::capy::task<void> write(write_job job, int& code)
    {
        auto const result = co_await storage_->run(std::move(job));
        ++observer_.resumed;
        code = result ? 0 : result.error().code;
    }

    boost::capy::task<void> write_repeatedly(int rounds, int& refused)
    {
        for (int round = 0; round < rounds; ++round)
        {
            auto const result = co_await storage_->run([](sqlite_database& db) { return checked(db.exec("UPDATE items SET parent=NULL WHERE id=1")); });
            refused += result ? 0 : 1;
        }
    }

    boost::corosio::io_context io_context_;
    database::pointer storage_;
    sqlite_database reader_;
    commit_observer observer_;
};

using ids = std::vector<std::int64_t>;

void commits_queued_writes_once(writer_fixture& writer)
{
    assert(writer.run({insert(1), insert_pair(2, 3), insert(4)}) == std::vector<int>({0, 0, 0}));
    assert(writer.observer().commits == 1);
    assert(writer.observer().resumed_before_commit == 0);
    assert(writer.stored() == ids({1, 2, 3, 4}));
}

void keeps_neighbours_of_a_failing_write(writer_fixture& writer)
{
    auto const orphan = [](sqlite_database& db) { return checked(db.exec("INSERT INTO items(id,parent) VALUES(10,999)")); };
    auto const codes = writer.run({insert(5), insert_pair(6, 1), orphan, insert(7)});
    assert(codes[0] == 0 && codes[3] == 0);
    assert(codes[1] == SQLITE_CONSTRAINT_PRIMARYKEY);
    assert(codes[2] == SQLITE_CONSTRAINT_FOREIGNKEY);
    assert(writer.stored() == ids({1, 2, 3, 4, 5, 7}));
}

void fails_every_write_when_the_commit_fails(writer_fixture& writer)
{
    auto const before = writer.stored();
    writer.observer().refuse = true;
    assert(writer.run({insert(20), insert(1), insert(21)}) ==
           std::vector<int>({SQLITE_CONSTRAINT_COMMITHOOK, SQLITE_CONSTRAINT_PRIMARYKEY, SQLITE_CONSTRAINT_COMMITHOOK}));
    assert(writer.stored() == before);
    writer.observer().refuse = false;
    assert(writer.run({insert(20), insert(21)}) == std::vector<int>({0, 0}));
}

void restarts_after_losing_the_transaction(writer_fixture& writer)
{
    auto const lose = [](sqlite_database& db) { return checked(db.exec("ROLLBACK")); };
    auto const codes = writer.run({insert(30), lose, insert(31), insert(32)});
    assert(codes[0] != 0 && codes[1] != 0 && codes[2] == 0 && codes[3] == 0);
    auto const stored = writer.stored();
    assert(!std::ranges::contains(stored, 30) && std::ranges::contains(stored, 31) && std::ranges::contains(stored, 32));
}

void runs_a_single_write_without_a_group(writer_fixture& writer)
{
    auto const alone = [](sqlite_database& db) -> write_result
    {
        assert(!db.in_transaction());
        return checked(db.exec("INSERT INTO items(id) VALUES(40)"));
    };
    assert(writer.run({alone}) == std::vector<int>({0}));
}

void splits_a_long_queue(writer_fixture& writer)
{
    std::vector<write_job> jobs;
    for (int id = 100; id < 300; ++id)
    {
        jobs.push_back(insert(id));
    }
    assert(writer.run(jobs) == std::vector<int>(200, 0));
    assert(writer.observer().commits == 4);
}

void accepts_sustained_writes(writer_fixture& writer) { assert(writer.refused_while_busy(32, 100) == 0); }

}

int main(int argc, char** argv)
{
    assert(argc == 2);
    auto const path = std::filesystem::path(argv[1]) / "grouped.sqlite3";
    std::filesystem::remove(path);
    writer_fixture writer(path.string());
    commits_queued_writes_once(writer);
    keeps_neighbours_of_a_failing_write(writer);
    fails_every_write_when_the_commit_fails(writer);
    restarts_after_losing_the_transaction(writer);
    runs_a_single_write_without_a_group(writer);
    splits_a_long_queue(writer);
    accepts_sustained_writes(writer);
    std::cout << "PASS grouped writes resume after one durable commit and fail alone or together\n";
}
