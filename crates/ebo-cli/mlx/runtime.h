#pragma once
#include <mlx/mlx.h>
#include <nlohmann/json.hpp>
#include <cmath>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <set>
#include <unordered_map>
#include <variant>
#include <sys/sysctl.h>

namespace mx = mlx::core;
namespace fs = std::filesystem;
using Json = nlohmann::json;
using Array = mx::array;
using Weights = std::unordered_map<std::string, Array>;

struct Affine4 {
    Array codes, scales, offsets;

    Affine4(Array w, Array s, Array b, int group=64):codes(w),scales(s),offsets(b) {
        if (group!=64 || w.ndim()!=2 || w.dtype()!=mx::uint32 ||
            s.ndim()!=2 || s.shape()!=b.shape() || s.dtype()!=b.dtype() ||
            (s.dtype()!=mx::float32 && s.dtype()!=mx::bfloat16 && s.dtype()!=mx::float16) ||
            s.shape(0)!=w.shape(0) || s.shape(1)<=0 || 8LL*s.shape(1)!=w.shape(1))
            throw std::runtime_error("expected affine UInt32 codes and matching group-64 scales/offsets");
    }
    Array project(const Array& x) const {
        if (x.shape(-1)!=64LL*scales.shape(1))
            throw std::runtime_error("packed projection input width mismatch");
        return mx::quantized_matmul(mx::astype(x,mx::float32),codes,scales,offsets,true,64,4);
    }
    Array rows(const Array& ids) const {
        return mx::dequantize(mx::take(codes,ids,0),mx::take(scales,ids,0),
                              mx::take(offsets,ids,0),64,4,"affine",std::nullopt,mx::float32);
    }
};

inline Affine4 packed(const Weights& w,const std::string& key) {
    return {w.at(key+".weight"),w.at(key+".scales"),w.at(key+".biases")};
}

// Avoid MLX type promotion expanding a whole BF16 matrix for each FP32 input.
inline Array product(const Array& x,const Array& w) {
    if (w.dtype()==mx::bfloat16)
        return mx::astype(mx::matmul(mx::astype(x,mx::bfloat16),w),mx::float32);
    return mx::matmul(x,w);
}

inline void stats(size_t loaded) {
    if (std::getenv("EBO_MLX_STATS"))
        std::cerr<<"mlx_stats "<<Json{{"loaded_bytes",loaded},{"peak_bytes",mx::get_peak_memory()},
                                      {"cache_bytes",mx::get_cache_memory()}}<<std::endl;
}

inline void validate_affine(const Json& cfg,const std::string& key) {
    auto check=[&](const Json& q) {
        if (q.at("bits")!=4 || q.at("group_size")!=64 || q.value("mode","affine")!="affine")
            throw std::runtime_error("expected affine group-64 4-bit weights: "+key);
    };
    for (auto label:{"quantization","quantization_config"}) {
        if (!cfg.contains(label)) continue;
        const auto& q=cfg.at(label);
        check(q);
        if (q.contains(key)) check(q.at(key));
    }
}

inline Json read_json(const fs::path& path) {
    std::ifstream file(path);
    if (!file) throw std::runtime_error("cannot open " + path.string());
    return Json::parse(file);
}

// Reserve room for other applications, the allocator, and both sides of a
// KV cache append. Reject before loading any tensors on automatic selection.
inline void check_budget(const Json& plan,const Json& cfg,double bytes) {
    uint64_t physical=0;
    size_t length=sizeof(physical);
    if (sysctlbyname("hw.memsize",&physical,&length,nullptr,0)!=0 || !physical)
        throw std::runtime_error("cannot determine unified memory size");
    int pressure=0;
    length=sizeof(pressure);
    if (sysctlbyname("kern.memorystatus_vm_pressure_level",&pressure,&length,nullptr,0)==0 &&
        (pressure & 4)) throw std::runtime_error("critical system memory pressure");
    constexpr double MiB=1048576;
    double budget=std::min(physical*0.4,double(mx::get_memory_limit()));
    if (auto limit=std::getenv("EBO_MLX_MAX_MIB")) {
        size_t end=0;
        double mib=std::stod(limit,&end);
        if (limit[end] || !std::isfinite(mib) || mib<0) throw std::runtime_error("invalid EBO_MLX_MAX_MIB");
        budget=std::min(budget,mib*MiB);
    }
    double width=cfg.value("hidden_size",cfg.value("n_embd",0.0));
    double layers=cfg.value("num_hidden_layers",cfg.value("n_layer",0.0));
    double kv=cfg.contains("head_dim") && cfg.contains("num_key_value_heads")
        ? cfg.at("head_dim").get<double>()*cfg.at("num_key_value_heads").get<double>() : width;
    double cache=plan.at("cached").get<bool>() ? 16*kv*layers*plan.at("context").get<double>() : 0;
    double batch=plan.at("batch").get<double>();
    double scratch=4*batch*(cfg.at("vocab_size").get<double>()+16*width);
    double required=bytes+cache+scratch+512*MiB;
    if (!(required>=0 && required<=budget))
        throw std::runtime_error("MLX estimate "+std::to_string(required/MiB)+
                                 " MiB exceeds budget "+std::to_string(budget/MiB)+" MiB");
}

inline Weights load(const fs::path& root, const Json& cfg,const Json& plan=nullptr) {
    mx::set_default_device(mx::Device::gpu);
    mx::set_cache_limit(256 << 20);
    std::set<std::string> files;
    Json mapping;
    auto index = root / "model.safetensors.index.json";
    if (fs::exists(index)) {
        mapping = read_json(index).at("weight_map");
        if (!mapping.is_object()) throw std::runtime_error("invalid weight map");
        for (const auto& file : mapping) files.insert(file.get<std::string>());
    } else {
        files.insert("model.safetensors");
    }
    double bytes=0;
    for (const auto& file : files) {
        if (file.find_first_of("/\\") != std::string::npos ||
            file.find('\0') != std::string::npos || !file.ends_with(".safetensors"))
            throw std::runtime_error("invalid shard name");
        bytes+=fs::file_size(root/file);
    }
    if (!plan.is_null() && plan.at("auto").get<bool>()) check_budget(plan,cfg,bytes);
    Weights weights;
    for (const auto& file : files) {
        auto [part, metadata] = mx::load_safetensors((root / file).string());
        std::vector<Array> pending;
        for (const auto& [name, x] : part) {
            if ((!mapping.is_null() && mapping.at(name) != file) || weights.contains(name))
                throw std::runtime_error("inconsistent shard index: " + name);
            if (x.dtype()==mx::uint32 && name.ends_with(".weight"))
                validate_affine(cfg,name.substr(0,name.size()-7));
            else if (x.dtype()!=mx::float32 && x.dtype()!=mx::bfloat16 && x.dtype()!=mx::float16)
                throw std::runtime_error("unsupported weight dtype: "+name);
            // Keep matrices and packed metadata in checkpoint storage. Norm vectors are small.
            auto value = (x.ndim()==1 || (x.dtype()==mx::float16 &&
                         !name.ends_with(".scales") && !name.ends_with(".biases")))
                         ? mx::astype(x,mx::float32) : x;
            weights.emplace(name, value);
            pending.push_back(value);
        }
        mx::eval(std::move(pending));
    }
    if (!mapping.is_null() && weights.size() != mapping.size())
        throw std::runtime_error("incomplete shard index");
    for (const auto& [name,x] : weights)
        if (x.dtype()==mx::uint32) packed(weights,name.substr(0,name.size()-7));
    if (cfg.value("tie_word_embeddings", false) && weights.contains("model.embed_tokens.weight")
        && !weights.contains("lm_head.weight")) {
        weights.emplace("lm_head.weight", weights.at("model.embed_tokens.weight"));
        if (weights.at("lm_head.weight").dtype()==mx::uint32)
            for (std::string suffix:{".scales",".biases"})
                if (!weights.emplace("lm_head"+suffix,weights.at("model.embed_tokens"+suffix)).second)
                    throw std::runtime_error("ambiguous packed output metadata");
    }
    return weights;
}

inline Array gelu_new(const Array& x) {
    return 0.5f * x * (1.f + mx::tanh(0.79788456f * (x + 0.044715f * x * x * x)));
}

// Ebo uses [heads, time, width]. MLX SDPA also takes a batch axis.
struct Cache {
    std::unordered_map<int, std::pair<Array, Array>> layers;

    Array attend(const Array& q, Array k, Array v, int layer, int pos, int n) {
        if (layer < 0 || q.ndim()!=3 || k.ndim()!=3 || v.shape()!=k.shape() ||
            q.shape(1)!=n || k.shape(1)!=n || q.shape(2)!=k.shape(2) ||
            k.shape(0)<=0 || q.shape(0)%k.shape(0)!=0 || q.shape(2)<=0)
            throw std::runtime_error("invalid cachedAttention inputs");
        auto it=layers.find(layer);
        int offset=it==layers.end() ? 0 : it->second.first.shape(1);
        if (offset!=pos) throw std::runtime_error("duplicate or inconsistent cache position");
        if (offset) {
            k=mx::concatenate({it->second.first,k},1);
            v=mx::concatenate({it->second.second,v},1);
        }
        layers.insert_or_assign(layer,std::make_pair(k,v));
        return mx::squeeze(mx::fast::scaled_dot_product_attention(
            mx::expand_dims(q,0),mx::expand_dims(k,0),mx::expand_dims(v,0),
            1.f/std::sqrt(float(q.shape(2))),n>1 ? "causal" : ""),0);
    }

    void evaluate(const Array& output) const {
        std::vector<Array> pending{output};
        for (const auto& [id, kv] : layers) {
            pending.push_back(kv.first);
            pending.push_back(kv.second);
        }
        mx::eval(std::move(pending));
    }
};
