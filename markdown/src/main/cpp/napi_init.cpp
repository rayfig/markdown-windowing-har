#include "napi/native_api.h"

#include <cstdint>
#include <memory>
#include <string>

extern "C" char *wenfolio_plan_large_markdown(const uint8_t *bytes, size_t size);
extern "C" void wenfolio_free_markdown_plan(char *value);

namespace {

constexpr const char *PLAN_FAILED = "markdown-plan-unavailable";
constexpr size_t MAX_MARKDOWN_BYTES = 5 * 1024 * 1024 + 128 * 1024;

struct MarkdownPlanJob {
    napi_async_work work = nullptr;
    napi_deferred deferred = nullptr;
    std::string markdown;
    std::unique_ptr<char, decltype(&wenfolio_free_markdown_plan)> response{nullptr, wenfolio_free_markdown_plan};
};

napi_value Fail(napi_env env)
{
    napi_throw_error(env, PLAN_FAILED, PLAN_FAILED);
    return nullptr;
}

void Execute(napi_env, void *data)
{
    auto &job = *static_cast<MarkdownPlanJob *>(data);
    job.response.reset(wenfolio_plan_large_markdown(
        reinterpret_cast<const uint8_t *>(job.markdown.data()), job.markdown.size()));
    std::string().swap(job.markdown);
}

void Complete(napi_env env, napi_status status, void *data)
{
    std::unique_ptr<MarkdownPlanJob> job(static_cast<MarkdownPlanJob *>(data));
    napi_value response = nullptr;
    if (status == napi_ok && job->response &&
        napi_create_string_utf8(env, job->response.get(), NAPI_AUTO_LENGTH, &response) == napi_ok) {
        napi_resolve_deferred(env, job->deferred, response);
    } else {
        napi_value message = nullptr;
        napi_value error = nullptr;
        if (napi_create_string_utf8(env, PLAN_FAILED, NAPI_AUTO_LENGTH, &message) == napi_ok &&
            napi_create_error(env, nullptr, message, &error) == napi_ok) {
            napi_reject_deferred(env, job->deferred, error);
        }
    }
    napi_delete_async_work(env, job->work);
}

napi_value PlanLargeMarkdown(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value input = nullptr;
    size_t size = 0;
    if (napi_get_cb_info(env, info, &argc, &input, nullptr, nullptr) != napi_ok || argc != 1 ||
        napi_get_value_string_utf8(env, input, nullptr, 0, &size) != napi_ok || size > MAX_MARKDOWN_BYTES) {
        return Fail(env);
    }
    auto job = std::make_unique<MarkdownPlanJob>();
    job->markdown.resize(size + 1);
    size_t copied = 0;
    if (napi_get_value_string_utf8(env, input, job->markdown.data(), job->markdown.size(), &copied) != napi_ok ||
        copied != size) {
        return Fail(env);
    }
    job->markdown.resize(size);

    napi_value name = nullptr;
    napi_value promise = nullptr;
    if (napi_create_string_utf8(env, "PlanLargeMarkdown", NAPI_AUTO_LENGTH, &name) != napi_ok ||
        napi_create_promise(env, &job->deferred, &promise) != napi_ok ||
        napi_create_async_work(env, nullptr, name, Execute, Complete, job.get(), &job->work) != napi_ok) {
        return Fail(env);
    }
    if (napi_queue_async_work(env, job->work) != napi_ok) {
        napi_delete_async_work(env, job->work);
        return Fail(env);
    }
    job.release();
    return promise;
}

napi_value Init(napi_env env, napi_value exports)
{
    napi_property_descriptor method = {
        "planLargeMarkdown", nullptr, PlanLargeMarkdown, nullptr, nullptr, nullptr, napi_default, nullptr
    };
    if (napi_define_properties(env, exports, 1, &method) != napi_ok) {
        return Fail(env);
    }
    return exports;
}

napi_module module = {1, 0, nullptr, Init, "wenfolio_markdown_windowing", nullptr, {0}};

__attribute__((constructor)) void RegisterMarkdownModule()
{
    napi_module_register(&module);
}

} // namespace
