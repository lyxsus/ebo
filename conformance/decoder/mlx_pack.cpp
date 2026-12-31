// Convert a local dense Qwen3 checkpoint for matched, token-ID-only trials.
#include "../../crates/ebo-cli/mlx/runtime.h"

int main(int argc,char** argv) {
    try {
        if (argc!=3) throw std::runtime_error("usage: mlx-pack DENSE NEW_DIRECTORY");
        fs::path root(argv[1]), dest(argv[2]);
        auto cfg=read_json(root/"config.json");
        if (cfg.at("model_type")!="qwen3" || cfg.contains("quantization") ||
            cfg.contains("quantization_config")) throw std::runtime_error("expected dense Qwen3");
        auto index=root/"model.safetensors.index.json";
        std::set<std::string> files;
        Json map;
        if (fs::exists(index)) {
            map=read_json(index).at("weight_map");
            for (const auto& f:map) files.insert(f.get<std::string>());
        } else files.insert("model.safetensors");
        if (!fs::create_directory(dest)) throw std::runtime_error("output must be new");
        mx::set_cache_limit(64<<20);
        Weights packed;
        std::set<std::string> seen;
        for (const auto& file:files) {
            if (file.find_first_of("/\\")!=std::string::npos || file.find('\0')!=std::string::npos ||
                !file.ends_with(".safetensors")) throw std::runtime_error("invalid shard name");
            auto [part,metadata]=mx::load_safetensors((root/file).string());
            while (!part.empty()) {
                auto node=part.extract(part.begin());
                auto& key=node.key();
                auto& x=node.mapped();
                if ((!map.is_null() && map.at(key)!=file) || !seen.insert(key).second ||
                    !key.ends_with(".weight")) throw std::runtime_error("invalid weight "+key);
                if (x.ndim()==1) {
                    packed.emplace(key,x);
                    continue;
                }
                if (x.ndim()!=2 || x.shape(1)%64) throw std::runtime_error("unsupported shape "+key);
                auto q=mx::quantize(x,64,4,"affine");
                mx::eval(q);
                auto base=key.substr(0,key.size()-7);
                packed.emplace(key,q.at(0));
                packed.emplace(base+".scales",q.at(1));
                packed.emplace(base+".biases",q.at(2));
            }
        }
        if (!map.is_null() && map.size()!=seen.size()) throw std::runtime_error("missing weights");
        mx::save_safetensors((dest/"model.safetensors").string(),packed,{{"format","mlx"}});
        cfg["quantization"]={{"group_size",64},{"bits",4},{"mode","affine"}};
        std::ofstream out(dest/"config.json");
        out<<cfg.dump(2)<<std::endl;
        if (!out) throw std::runtime_error("config write failed");
        if (fs::exists(root/"generation_config.json"))
            fs::copy_file(root/"generation_config.json",dest/"generation_config.json");
        std::cout<<packed.size()<<" arrays, "<<fs::file_size(dest/"model.safetensors")<<" bytes\n";
    } catch(const std::exception& e) {
        std::cerr<<e.what()<<std::endl;
        return 1;
    }
}
