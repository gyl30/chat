#ifndef CHAT_CLIENT_SRC_TRANSFER_SLOTS_HPP
#define CHAT_CLIENT_SRC_TRANSFER_SLOTS_HPP

#include <coroutine>
#include <cstddef>
#include <deque>
#include <mutex>
#include <utility>

#include <boost/capy/continuation.hpp>
#include <boost/capy/ex/io_env.hpp>

class transfer_slots
{
   public:
    explicit transfer_slots(std::size_t capacity) : available_(capacity) {}
    transfer_slots(transfer_slots const&) = delete;
    transfer_slots& operator=(transfer_slots const&) = delete;

    class lease
    {
       public:
        explicit lease(transfer_slots& owner) : owner_(&owner) {}
        lease(lease&& other) noexcept : owner_(std::exchange(other.owner_, nullptr)) {}
        lease& operator=(lease&&) = delete;
        ~lease()
        {
            if (owner_)
            {
                owner_->release();
            }
        }

       private:
        transfer_slots* owner_;
    };

    auto acquire() { return operation{*this, {}, {}}; }

   private:
    struct waiter
    {
        boost::capy::continuation continuation;
        boost::capy::executor_ref executor;
    };

    struct operation
    {
        transfer_slots& owner;
        waiter item;
        bool queued;

        bool await_ready() const noexcept { return false; }

        std::coroutine_handle<> await_suspend(std::coroutine_handle<> handle, boost::capy::io_env const* environment)
        {
            item.continuation.h = handle;
            item.executor = environment->executor;
            std::lock_guard lock(owner.mutex_);
            if (owner.available_ > 0)
            {
                --owner.available_;
                return handle;
            }
            owner.waiters_.push_back(&item);
            return std::noop_coroutine();
        }

        lease await_resume() { return lease(owner); }
    };

    void release()
    {
        std::lock_guard lock(mutex_);
        if (waiters_.empty())
        {
            ++available_;
            return;
        }
        auto* next = waiters_.front();
        waiters_.pop_front();
        next->executor.post(next->continuation);
    }

    std::mutex mutex_;
    std::size_t available_;
    std::deque<waiter*> waiters_;
};

#endif
