#include "runtime.h"
#include <cstdio>
#include <cstring>

// Shape arithmetic stays on the host. No tensor is read back during a pass.
using Parts = std::vector<Array>;
struct Indices {
    Array data;
    int low, high;
};
using Value = std::variant<double,Array,Parts,mx::Shape,Indices,Affine4>;
struct Instruction {
    std::string op;
    std::vector<size_t> inputs;
    Json data;
};

struct Graph {
    std::vector<Instruction> code;
    size_t output;
    Cache cache;
    const Weights& weights;
    int position=0, count=0;

    Graph(const Json& graph,const Weights& w):output(graph.at("output")),weights(w) {
        for (const auto& row : graph.at("code")) {
            code.push_back({row.at(0),row.at(1).get<std::vector<size_t>>(),row.at(2)});
            if (code.back().op=="weight" && !weights.contains(code.back().data.get<std::string>()))
                throw std::runtime_error("missing weight "+code.back().data.dump());
        }
    }

    Value apply(const Instruction& inst,const std::vector<Value>& slots,const Indices& ids) {
        const auto& op=inst.op;
        auto arg=[&](size_t i)->const Value& {return slots.at(inst.inputs.at(i));};
        auto number=[&](size_t i){return std::get<double>(arg(i));};
        auto integer=[&](size_t i){
            double x=number(i);
            if (!(x>=INT_MIN && x<=INT_MAX && x==std::trunc(x)))
                throw std::runtime_error("expected integer dimension or index");
            return int(x);
        };
        auto tensor=[&](size_t i)->Array {
            if (auto xs=std::get_if<Indices>(&arg(i))) return xs->data;
            if (auto s=std::get_if<double>(&arg(i))) return Array(float(*s));
            return std::get<Array>(arg(i));
        };
        if (op=="tokens") return ids;
        if (op=="position") return double(position);
        if (op=="weight") return weights.at(inst.data.get<std::string>());
        if (op=="number") return inst.data.get<double>();
        if (op=="shape") {
            mx::Shape shape;
            for (size_t i=0;i<inst.inputs.size();++i) shape.push_back(integer(i));
            return shape;
        }
        if (op=="arange") {
            bool short_form=inst.inputs.size()==1;
            int start=short_form ? 0 : integer(0);
            int end=integer(short_form ? 0 : 1);
            int step=short_form ? 1 : integer(2);
            if (!step) throw std::runtime_error("zero arange step");
            auto xs=mx::arange(start,end,step);
            int last=xs.size() ? int(start+(int64_t(xs.size())-1)*step) : start;
            return Indices{xs,std::min(start,last),std::max(start,last)};
        }
        if (op=="index") {
            int index=integer(1);
            if (auto xs=std::get_if<Parts>(&arg(0))) return xs->at(index);
            auto x=tensor(0);
            if (index<0 || index>=x.shape(0)) throw std::runtime_error("index outside tensor");
            return mx::take(x,index,0);
        }
        if (std::holds_alternative<double>(arg(0))) {
            double a=number(0);
            if (op=="neg") return -a;
            if (op=="sqrt") return std::sqrt(a);
            if (inst.inputs.size()==2 && std::holds_alternative<double>(arg(1))) {
                double b=number(1);
                if (op=="+") return a+b;
                if (op=="-") return a-b;
                if (op=="*") return a*b;
                if (op=="/") return a/b;
                if (op=="^") return std::pow(a,b);
            }
        }
        if (op=="quantizedWeight") return Affine4(tensor(0),tensor(1),tensor(2),integer(3));
        if (op=="linear") return std::get<Affine4>(arg(1)).project(tensor(0));
        if (op=="gather") {
            auto xs=std::get_if<Indices>(&arg(1));
            if (!xs) throw std::runtime_error("gather requires tokens or arange indices");
            auto q=std::get_if<Affine4>(&arg(0));
            auto table=q ? q->codes : tensor(0);
            if (!q && table.dtype()==mx::uint32) throw std::runtime_error("packed gather requires quantizedWeight");
            if (xs->data.size() && (xs->low<0 || xs->high>=table.shape(0)))
                throw std::runtime_error("gather outside tensor");
            return q ? q->rows(xs->data) : mx::astype(mx::take(table,xs->data,0),mx::float32);
        }
        auto x=tensor(0);
        if (op=="+") return x+tensor(1);
        if (op=="-") return x-tensor(1);
        if (op=="*") return x*tensor(1);
        if (op=="/") return x/tensor(1);
        if (op=="^") return mx::power(x,tensor(1));
        if (op=="@") return product(x,tensor(1));
        if (op=="neg") return -x;
        if (op=="count") return double(x.shape(0));
        if (op=="toFloat32") return mx::astype(x,mx::float32);
        if (op=="reshape") return mx::reshape(x,std::get<mx::Shape>(arg(1)));
        if (op=="transpose") return mx::swapaxes(x,integer(1),integer(2));
        if (op=="repeatAxis") return mx::repeat(x,integer(1),integer(2));
        if (op=="chunk") {
            if (integer(1)<=0 || x.shape(-1)%integer(1)) throw std::runtime_error("invalid chunk");
            return mx::split(x,integer(1),-1);
        }
        if (op=="concatLast") return mx::concatenate({x,tensor(1)},-1);
        if (op=="meanLast") return mx::mean(x,-1,true);
        if (op=="sqrt") return mx::sqrt(x);
        if (op=="rsqrt") return mx::rsqrt(x);
        if (op=="cos") return mx::cos(x);
        if (op=="sin") return mx::sin(x);
        if (op=="tanh") return mx::tanh(x);
        if (op=="exp") return mx::exp(x);
        if (op=="sigmoid") return mx::sigmoid(x);
        if (op=="silu") return x*mx::sigmoid(x);
        if (op=="geluNew") return gelu_new(x);
        if (op=="layerNorm") return mx::fast::layer_norm(x,tensor(1),tensor(2),number(3));
        if (op=="addmm") {
            auto w=tensor(2);
            if (w.dtype()==mx::bfloat16) return x+product(tensor(1),w);
            return mx::addmm(x,tensor(1),w);
        }
        if (op=="softmax") return mx::softmax(x,-1);
        if (op=="causalMask") {
            auto mask=mx::tril(mx::ones({x.shape(-2),x.shape(-1)},mx::bool_));
            return mx::where(mask,x,Array(-INFINITY));
        }
        if (op=="cachedAttention")
            return cache.attend(x,tensor(1),tensor(2),integer(3),position,count);
        throw std::runtime_error("unknown instruction "+op);
    }

    void truncate(int kept) {
        if (kept<0 || kept>position) throw std::runtime_error("invalid cache rewind");
        if (!kept) cache.layers.clear();
        else if (kept<position) {
            for (auto& [layer,kv] : cache.layers) {
                for (auto x:{&kv.first,&kv.second})
                    *x=mx::slice(*x,{0,0,0},{x->shape(0),kept,x->shape(2)});
            }
        }
        position=kept;
    }

    int pass(int pos, const int32_t* ids, int n, int vocab, bool prefill,
             bool save, bool sample, uint8_t* data, size_t capacity) {
        if (!ids || n<=0 || pos!=position || n>INT_MAX-position || vocab<=0)
            throw std::runtime_error("invalid MLX input");
        count=n;
        auto [low,high]=std::minmax_element(ids,ids+n);
        // The iterator constructor copies the borrowed token buffer.
        Indices tokens{Array(ids,{count},mx::int32),*low,*high};
        std::vector<Value> slots;
        slots.reserve(code.size());
        for (const auto& step : code) {
            try { slots.push_back(apply(step,slots,tokens)); }
            catch (const std::exception& e) {
                throw std::runtime_error(step.op+" at slot "+std::to_string(slots.size())+": "+e.what());
            }
        }
        auto logits=std::get<Array>(slots.at(output));
        slots.clear();
        if (logits.shape()!=mx::Shape{count,vocab} || logits.dtype()!=mx::float32)
            throw std::runtime_error("expected FP32 logits [tokens, vocabulary]");
        if (!cache.layers.empty()) position+=count;
        if (prefill && !save) {
            cache.evaluate(tokens.data);
            return -1;
        }
        auto row=mx::take(logits,count-1,0);
        auto result=save ? mx::contiguous(logits) :
                    sample ? mx::contiguous(row) : mx::argmax(row);
        cache.evaluate(result);
        if (save || sample) {
            if (!data || capacity!=result.nbytes()) throw std::runtime_error("MLX output size mismatch");
            std::memcpy(data,result.data<float>(),capacity);
        }
        if (prefill || sample) return -1;
        return (save ? mx::argmax(row) : result).item<uint32_t>();
    }
};

// Optional dynamic dependency. CPU and native Metal remain usable without MLX.
namespace mlx::core { const char* version() __attribute__((weak_import)); }

namespace {
struct Session {
    Weights weights;
    size_t loaded;
    Graph graph;
    Session(const fs::path& root,const Json& plan):
        weights(load(root,read_json(root/"config.json"),plan)),
        loaded(mx::get_active_memory()),graph(plan,weights) {
        mx::eval(mx::arange(2)+1);
    }
};

// The caller owns all buffers. No exceptions cross the Rust ABI.
template<class F>
bool checked(char* error,size_t capacity,F action) noexcept {
    try {
        action();
        return true;
    } catch (const std::exception& e) {
        std::snprintf(error,capacity,"%s",e.what());
    } catch (...) {
        std::snprintf(error,capacity,"unknown MLX failure");
    }
    return false;
}
}

extern "C" bool ebo_mlx_open(const char* root,const char* plan,void** out,
                             char* error,size_t capacity) noexcept {
    return checked(error,capacity,[&] {
        if (!mx::version) throw std::runtime_error("MLX shared library unavailable");
        if (!mx::gpu::is_available()) throw std::runtime_error("no MLX GPU");
        *out=new Session(root,Json::parse(plan));
    });
}

extern "C" bool ebo_mlx_pass(void* handle,int32_t position,const int32_t* ids,
                             int32_t n,int32_t vocab,bool prefill,bool save,bool sample,
                             uint8_t* data,size_t bytes,int32_t* next,
                             char* error,size_t capacity) noexcept {
    return checked(error,capacity,[&] {
        *next=static_cast<Session*>(handle)->graph.pass(position,ids,n,vocab,prefill,
                                                       save,sample,data,bytes);
    });
}

extern "C" bool ebo_mlx_truncate(void* handle,int32_t kept,char* error,size_t capacity) noexcept {
    return checked(error,capacity,[&] {static_cast<Session*>(handle)->graph.truncate(kept);});
}

extern "C" void ebo_mlx_close(void* handle) noexcept {
    auto session=static_cast<Session*>(handle);
    try { stats(session->loaded); } catch (...) { /* diagnostics cannot prevent cleanup */ }
    delete session;
}
