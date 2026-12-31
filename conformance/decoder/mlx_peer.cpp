// Direct MLX benchmark only. No Ebo graph, interpreter or IPC.
#include "../../crates/ebo-cli/mlx/runtime.h"
#include <chrono>

struct Peer {
    const Json& config;
    const Weights& w;
    Cache cache;

    Array gpt2(Array tokens,int pos,int n) {
        int width=config.at("n_embd"), heads=config.at("n_head");
        int layers=config.at("n_layer");
        float eps=config.at("layer_norm_epsilon");
        auto norm=[&](Array x,const std::string& key) {
            return mx::fast::layer_norm(x,w.at(key+".weight"),w.at(key+".bias"),eps);
        };
        auto project=[&](Array x,const std::string& key) {
            return mx::addmm(w.at(key+".bias"),x,w.at(key+".weight"));
        };
        auto split=[&](Array x) {
            return mx::swapaxes(mx::reshape(x,{n,heads,width/heads}),0,1);
        };
        auto table=w.at("wte.weight");
        auto x=mx::take(table,tokens,0)+mx::take(w.at("wpe.weight"),mx::arange(pos,pos+n),0);
        for (int i=0;i<layers;++i) {
            auto p="h."+std::to_string(i)+".";
            auto parts=mx::split(project(norm(x,p+"ln_1"),p+"attn.c_attn"),3,-1);
            auto a=cache.attend(split(parts[0]),split(parts[1]),split(parts[2]),i,pos,n);
            x=x+project(mx::reshape(mx::swapaxes(a,0,1),{n,width}),p+"attn.c_proj");
            auto y=gelu_new(project(norm(x,p+"ln_2"),p+"mlp.c_fc"));
            x=x+project(y,p+"mlp.c_proj");
        }
        return mx::matmul(norm(x,"ln_f"),mx::transpose(table));
    }

    Array qwen3(Array tokens,int pos,int n) {
        int dim=config.at("head_dim"),heads=config.at("num_attention_heads");
        int kv=config.at("num_key_value_heads"),layers=config.at("num_hidden_layers");
        float eps=config.at("rms_norm_eps"),base=config.at("rope_theta");
        auto embed=w.at("model.embed_tokens.weight");
        auto x=embed.dtype()==mx::uint32 ? packed(w,"model.embed_tokens").rows(tokens)
                                         : mx::astype(mx::take(embed,tokens,0),mx::float32);
        auto linear=[&](Array h,const std::string& key) {
            auto matrix=w.at(key+".weight");
            if (matrix.dtype()==mx::uint32) return packed(w,key).project(h);
            return product(h,mx::transpose(matrix));
        };
        for (int i=0;i<layers;++i) {
            auto p="model.layers."+std::to_string(i)+".";
            auto weight=[&](std::string key){return w.at(p+key+".weight");};
            auto project=[&](Array h,std::string key){
                return linear(h,p+key);
            };
            auto h=mx::fast::rms_norm(x,weight("input_layernorm"),eps);
            auto split=[&](std::string key,int count){
                auto a=project(h,"self_attn."+key+"_proj");
                return mx::swapaxes(mx::reshape(a,{n,count,dim}),0,1);
            };
            auto rotary=[&](std::string key,int count){
                auto a=mx::fast::rms_norm(split(key,count),weight("self_attn."+key+"_norm"),eps);
                return mx::fast::rope(a,dim,false,base,1.f,pos);
            };
            auto a=cache.attend(rotary("q",heads),rotary("k",kv),split("v",kv),i,pos,n);
            x=x+project(mx::reshape(mx::swapaxes(a,0,1),{n,heads*dim}),"self_attn.o_proj");
            h=mx::fast::rms_norm(x,weight("post_attention_layernorm"),eps);
            auto gate=project(h,"mlp.gate_proj");
            x=x+project(gate*mx::sigmoid(gate)*project(h,"mlp.up_proj"),"mlp.down_proj");
        }
        return linear(mx::fast::rms_norm(x,w.at("model.norm.weight"),eps),"lm_head");
    }
};

int main(int argc,char** argv) {
    using Clock=std::chrono::steady_clock;
    try {
        if (argc!=5) throw std::runtime_error("usage: mlx-peer MODEL ROOT IDS STEPS");
        std::string model=argv[1];
        fs::path root(argv[2]);
        auto ids=Json::parse(argv[3]).get<std::vector<int>>();
        int steps=std::stoi(argv[4]);
        auto cfg=read_json(root/"config.json");
        auto w=load(root,cfg);
        auto loaded=mx::get_active_memory();
        Peer peer{cfg,w,{}};
        int pos=0;
        std::vector<int> generated;
        auto start=Clock::now();
        for (int i=0;i<steps;++i) {
            int n=ids.size();
            Array tokens(ids.begin(),{n},mx::int32);
            auto logits=model=="gpt2" ? peer.gpt2(tokens,pos,n) : peer.qwen3(tokens,pos,n);
            auto best=mx::argmax(mx::take(logits,n-1,0));
            peer.cache.evaluate(best);
            int id=best.item<uint32_t>();
            if (i==0) start=Clock::now();
            generated.push_back(id);
            ids={id};
            pos+=n;
        }
        auto seconds=std::chrono::duration<double>(Clock::now()-start).count();
        stats(loaded);
        std::cout<<Json{{"generated",generated},{"decode_tps",(steps-1)/seconds}}<<std::endl;
    } catch (const std::exception& e) {
        std::cerr<<e.what()<<std::endl;
        return 1;
    }
}
