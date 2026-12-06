#include "llama.h"

#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <memory>
#include <string>
#include <vector>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>

#include "ggml-backend.h"
#endif

namespace {
constexpr uint32_t max_message = 4096;
constexpr int32_t max_output_tokens = 512;

std::vector<llama_token> tokenize(const llama_vocab *vocab, const std::string &prompt) {
    std::vector<llama_token> tokens(prompt.size() + 16);
    const auto count = llama_tokenize(vocab, prompt.data(), static_cast<int32_t>(prompt.size()),
                                      tokens.data(), static_cast<int32_t>(tokens.size()), true, true);
    if (count <= 0) return {};
    tokens.resize(count);
    return tokens;
}

std::string complete(llama_context *context, const llama_vocab *vocab, const std::string &prompt) {
    llama_memory_clear(llama_get_memory(context), true);
    auto tokens = tokenize(vocab, prompt);
    if (tokens.empty() || tokens.size() + max_output_tokens > llama_n_ctx(context)) return {};
    if (llama_decode(context, llama_batch_get_one(tokens.data(), static_cast<int32_t>(tokens.size()))) != 0) return {};

    const std::unique_ptr<llama_sampler, decltype(&llama_sampler_free)>
        sampler(llama_sampler_init_greedy(), llama_sampler_free);
    if (!sampler) return {};

    std::string text;
    for (int32_t index = 0; index < max_output_tokens; ++index) {
        auto token = llama_sampler_sample(sampler.get(), context, -1);
        if (llama_vocab_is_eog(vocab, token)) return text;
        char piece[256];
        const auto length = llama_token_to_piece(vocab, token, piece, sizeof(piece), 0, false);
        if (length < 0 || text.size() + static_cast<size_t>(length) > max_message) return {};
        text.append(piece, static_cast<size_t>(length));
        if (llama_decode(context, llama_batch_get_one(&token, 1)) != 0) return {};
    }
    return {}; // Never return an unfinished edit.
}
}

int main(int argc, const char **argv) {
    if (argc != 3) return 1;
#ifdef _WIN32
    // The pipes carry binary lengths, which text mode would alter.
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    // The Windows release keeps its CPU code in DLLs beside the helper.
    ggml_backend_load_all();
#endif
    llama_backend_init();
    auto model_params = llama_model_default_params();
#if defined(__x86_64__)
    model_params.n_gpu_layers = 0;
#endif
    const std::unique_ptr<llama_model, decltype(&llama_model_free)>
        model(llama_model_load_from_file(argv[1], model_params), llama_model_free);
    if (!model) return 2;

    auto context_params = llama_context_default_params();
    context_params.n_ctx = 2048;
    context_params.n_threads = std::atoi(argv[2]);
    context_params.n_threads_batch = context_params.n_threads;
    const std::unique_ptr<llama_context, decltype(&llama_free)>
        context(llama_init_from_model(model.get(), context_params), llama_free);
    if (!context) return 3;
    const auto *vocab = llama_model_get_vocab(model.get());

    // Prepare the prompt and single-token inference paths before signalling ready.
    auto warmup = tokenize(vocab, "Ready.");
    if (warmup.empty() ||
        llama_decode(context.get(), llama_batch_get_one(warmup.data(), static_cast<int32_t>(warmup.size()))) != 0 ||
        llama_decode(context.get(), llama_batch_get_one(warmup.data(), 1)) != 0) return 4;
    llama_synchronize(context.get());
    llama_memory_clear(llama_get_memory(context.get()), true);
    std::cout.put('R').flush();

    // Native little-endian lengths on the supported Intel and Apple silicon Macs.
    uint32_t size = 0;
    while (std::cin.read(reinterpret_cast<char *>(&size), sizeof(size))) {
        if (size == 0 || size > max_message) return 5;
        std::string prompt(size, '\0');
        if (!std::cin.read(prompt.data(), size)) return 6;
        const auto text = complete(context.get(), vocab, prompt);
        llama_memory_clear(llama_get_memory(context.get()), true);
        size = static_cast<uint32_t>(text.size());
        std::cout.write(reinterpret_cast<const char *>(&size), sizeof(size));
        std::cout.write(text.data(), size).flush();
        if (!std::cout) return 7;
    }
    return 0;
}
