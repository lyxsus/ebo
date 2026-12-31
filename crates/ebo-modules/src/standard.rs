//! Canonical identities shared by linking, execution, static analysis and tools.
//! One namespace declares each name. Preludes open the names that programs use
//! together, so the same declaration can occur in several of them.
use std::{collections::BTreeMap, sync::OnceLock};

pub const REVISION: &str = "ebo-std/1";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Native {
    Namespace(Box<String>),
    Declaration(Box<String>),
}

/// The one namespace that declares each identity. Qualify an identity when
/// its public name is already used for another operation.
const HOMES: &[(&str, &[&str])] = &[
    ("path", &["extension", "fileName"]),
    ("xml", &["parseXml", "toXml"]),
    ("zlib", &["compress", "decompress"]),
    ("csv", &["parseCsv", "toCsv"]),
    (
        "json",
        &["isNull", "jsonKind", "null", "parseJson", "toJson"],
    ),
    ("encoding", &["digest", "fromUtf8", "sha256", "toUtf8"]),
    ("http", &["httpRequest", "cacheResponse"]),
    ("live", &["live::map", "start", "subscribe"]),
    ("incremental", &["incremental::replay"]),
    (
        "text",
        &[
            "codepoints",
            "findRegex",
            "format",
            "join",
            "lexRegex",
            "lines",
            "lower",
            "matchesRegex",
            "parseFloat",
            "parseInt",
            "replace",
            "replaceRegex",
            "split",
            "trim",
            "upper",
            "words",
        ],
    ),
    (
        "binary",
        &[
            "binaryResource",
            "byteLength",
            "fromBase64",
            "fromHex",
            "tensorBytes",
            "toBase64",
            "toHex",
        ],
    ),
    (
        "collections",
        &[
            "applyDelta",
            "at",
            "compactDelta",
            "concat",
            "count",
            "drop",
            "emptyMap",
            "entries",
            "fromEntries",
            "revise",
            "first",
            "get",
            "graphDelta",
            "groupByKey",
            "indexByKey",
            "iterate",
            "map",
            "materializeCounts",
            "minimum",
            "orderCapabilities",
            "ordered",
            "position",
            "put",
            "remember",
            "reverseDelta",
            "rowRecords",
            "rowTensors",
            "sortOrder",
            "take",
            "tensorGraph",
            "uniqueKeys",
            "watchChanges",
        ],
    ),
    (
        "columns",
        &[
            "choose",
            "columnAt",
            "columnSum",
            "columnValues",
            "combine",
            "equalRange",
            "expandRanges",
            "findText",
            "joinPairs",
            "matchTexts",
            "packColumn",
            "packTexts",
            "rangeSums",
            "rankTexts",
            "readColumn",
            "repeated",
            "runningSum",
            "searchTexts",
            "series",
            "sortIndex",
            "textIndex",
            "textsAt",
            "valueTexts",
            "whereTrue",
        ],
    ),
    (
        "diff",
        &[
            "batchMean",
            "gradient",
            "hessian",
            "hvp",
            "jacobian",
            "jvp",
            "recompute",
            "stopGradient",
            "valueAndGrad",
            "vjp",
        ],
    ),
    (
        "discovery",
        &[
            "answer",
            "buildIndex",
            "checkCut",
            "checkRetry",
            "compilePool",
            "compileQuery",
            "contains",
            "discover",
            "discoverChoice",
            "discoverGather",
            "discoverPool",
            "discoverQuery",
            "discoverTable",
            "discoverTop",
            "distinguish",
            "enumerate",
            "execute",
            "executeWeights",
            "expectPlan",
            "indexRevision",
            "lookup",
            "packIndex",
            "place",
            "preview",
            "represent",
            "runPlan",
            "size",
            "tableBytes",
            "updateIndex",
            "verifyExecution",
            "verifyIndex",
            "verifyTable",
            "verifyWeights",
        ],
    ),
    (
        "logic",
        &[
            "assembleCode",
            "claimOf",
            "conclusions",
            "derive",
            "discoverRules",
            "evidenceFor",
            "executeCode",
            "extend",
            "parseExpression",
            "parseProgram",
            "reviseProgram",
            "invokeGraph",
            "invokeScoped",
            "executionContext",
            "evaluate",
            "branch",
            "inspectContext",
            "emitValue",
            "resourcePage",
            "resourceRead",
            "parseSource",
            "proveRule",
            "reflect",
            "rule",
            "ruleResults",
            "syntaxRoot",
            "syntaxText",
            "theory",
            "verifyCode",
            "verifyEvidence",
            "verifyRule",
        ],
    ),
    (
        "math",
        &[
            "cholesky",
            "cos",
            "decode",
            "diag",
            "dropRows",
            "eigen",
            "encode",
            "erf",
            "exists",
            "exp",
            "fixpoint",
            "floor",
            "forall",
            "gcd",
            "GF",
            "lcm",
            "leastSquares",
            "log",
            "matrix",
            "max",
            "mean",
            "min",
            "norm",
            "objects",
            "onesLike",
            "orient",
            "pinv",
            "prove",
            "qr",
            "rank",
            "reduce",
            "rsqrt",
            "signbit",
            "simplify",
            "sin",
            "singleton",
            "solve",
            "solveReport",
            "sqrt",
            "square",
            "substitute",
            "successors",
            "sum",
            "svd",
            "tanh",
            "union",
            "vec",
            "witness",
            "zerosLike",
        ],
    ),
    (
        "nn",
        &[
            "adamw",
            "addmm",
            "arange",
            "argmax",
            "cachedAttention",
            "causalAttention",
            "causalMask",
            "causalSoftmax",
            "checkTraining",
            "chunk",
            "concatLast",
            "continueTraining",
            "crossEntropy",
            "dequantize",
            "expectation",
            "fakeQuantize",
            "featureGradients",
            "frame",
            "framePullback",
            "freeze",
            "gelu",
            "geluNew",
            "graphPullback",
            "int8Linear",
            "keyedScores",
            "layerNorm",
            "linear",
            "lora",
            "loraInit",
            "lossAfter",
            "lossBefore",
            "meanLast",
            "mergeLora",
            "modelBundle",
            "modelInfo",
            "parameterGradients",
            "propose",
            "quantize",
            "quantizedWeight",
            "relu",
            "repeatAxis",
            "restoreModel",
            "restoreTraining",
            "rmsNorm",
            "rope",
            "sampleToken",
            "scatterAdd",
            "scoreFrame",
            "scoreGraph",
            "sgd",
            "shard",
            "sigmoid",
            "silu",
            "softmax",
            "toFloat32",
            "topByScore",
            "trainFrame",
            "trainGraph",
            "trainingCheckpoint",
            "updatedScores",
        ],
    ),
    (
        "prelude",
        &[
            "caseOf",
            "checkRefinement",
            "if",
            "refine",
            "require",
            "variant",
        ],
    ),
    (
        "random",
        &[
            "bernoulli",
            "normal",
            "random",
            "shuffle",
            "substream",
            "uniform",
        ],
    ),
    ("relations", &["closure", "edge", "subjects", "transitive"]),
    (
        "rdf",
        &[
            "add",
            "advance",
            "asserted",
            "atLeast",
            "candidates",
            "canonicalize",
            "Cardinality",
            "checkTypes",
            "complete",
            "conforms",
            "current",
            "dataset",
            "describe",
            "editor",
            "equivalent",
            "exports",
            "fromTriples",
            "graphEntries",
            "identity",
            "instantiate",
            "intersectAll",
            "isomorphic",
            "known",
            "load",
            "location",
            "match",
            "materialize",
            "mergeExports",
            "moduleOf",
            "moduleRevision",
            "numericFields",
            "otherwise",
            "project",
            "properties",
            "remove",
            "reportGraph",
            "sameInstance",
            "schema",
            "selectGraph",
            "snapshot",
            "syntax",
            "termComponents",
            "iri",
            "literal",
            "quoted",
            "termInfo",
            "triples",
            "unique",
            "validate",
            "validators",
            "verifyWatch",
            "view",
            "vocabulary",
            "watch",
            "why",
            "whyNot",
        ],
    ),
    ("session", &["observe"]),
    (
        "tensor",
        &[
            "adjoint",
            "align",
            "anyOver",
            "appendRows",
            "applyMany",
            "asNat",
            "axesOf",
            "axis",
            "categorical",
            "cellEvidence",
            "checkDot",
            "columnKeys",
            "comparePlans",
            "completeRows",
            "contract",
            "dot",
            "dtype",
            "featureChanges",
            "featurize",
            "fill",
            "gather",
            "incidence",
            "inner",
            "inverse",
            "keyed",
            "keys",
            "linearAlgebra",
            "matmul",
            "positional",
            "present",
            "pullback",
            "reduceSum",
            "refreshFeatures",
            "reorder",
            "reshape",
            "resolveCells",
            "rowSums",
            "shapeOf",
            "slice",
            "storageSlot",
            "tabulate",
            "tensor",
            "toList",
            "transpose",
            "values",
            "weighted",
            "withAxes",
        ],
    ),
    (
        "types",
        &[
            "BFloat16",
            "Bit",
            "Bool",
            "Buffer",
            "Bytes",
            "Clause",
            "Complex",
            "Derivation",
            "Evidence",
            "FeatureCells",
            "Float16",
            "Float32",
            "Float64",
            "Graph",
            "Int",
            "IRI",
            "Iri",
            "List",
            "LookupTable",
            "Matrix",
            "Optimizer",
            "Path",
            "Pattern",
            "Rational",
            "Real",
            "Rows",
            "RuleDiscovery",
            "RulePlan",
            "RuleProof",
            "Snapshot",
            "String",
            "Syntax",
            "Tensor",
            "Term",
            "Theory",
            "Type",
            "Validation",
            "VerifiedCode",
            "ExecutionContext",
        ],
    ),
    (
        "ui",
        &[
            "cards",
            "diff",
            "diffByKey",
            "rankCards",
            "recheck",
            "scoreCards",
            "selectCard",
        ],
    ),
];

/// What a prelude opens besides the names of its own namespace.
const BUNDLES: &[(&str, &[&str])] = &[
    (
        "binary",
        &[
            "dtype", "gather", "reshape", "shapeOf", "slice", "tensor", "toList",
        ],
    ),
    ("diff", &["causalSoftmax", "erf", "relu", "sigmoid", "tanh"]),
    ("math", &["at", "count", "if"]),
    (
        "nn",
        &[
            "batchMean",
            "cos",
            "count",
            "dtype",
            "exp",
            "Float32",
            "Float64",
            "gather",
            "gradient",
            "iterate",
            "jvp",
            "log",
            "matmul",
            "mean",
            "recompute",
            "reshape",
            "rsqrt",
            "shapeOf",
            "sin",
            "slice",
            "sqrt",
            "stopGradient",
            "sum",
            "tanh",
            "tensor",
            "toList",
            "transpose",
            "uniform",
            "valueAndGrad",
            "vjp",
        ],
    ),
    (
        "prelude",
        &[
            "Bool",
            "Bytes",
            "candidates",
            "concat",
            "count",
            "dataset",
            "exists",
            "exports",
            "first",
            "Float32",
            "Float64",
            "forall",
            "Graph",
            "instantiate",
            "Int",
            "IRI",
            "isomorphic",
            "iterate",
            "List",
            "map",
            "match",
            "max",
            "mean",
            "mergeExports",
            "min",
            "moduleOf",
            "moduleRevision",
            "observe",
            "ordered",
            "Pattern",
            "Rational",
            "reduce",
            "sameInstance",
            "Snapshot",
            "snapshot",
            "String",
            "sum",
            "syntax",
            "take",
            "Tensor",
            "Term",
            "Type",
            "validate",
            "vocabulary",
            "why",
            "whyNot",
        ],
    ),
    ("relations", &["transpose"]),
    (
        "rdf",
        &[
            "at", "Bool", "cards", "concat", "count", "edge", "exists", "Int", "IRI", "List",
            "map", "max", "min", "observe", "shapeOf", "String", "subjects", "Term",
        ],
    ),
    ("tensor", &["Bool", "Float32", "Float64"]),
];

/// Requests that a host answers.
const HOST: &[&str] = &[
    "framePullback",
    "graphPullback",
    "load",
    "observe",
    "scoreFrame",
    "scoreGraph",
    "trainFrame",
    "trainGraph",
];
type Members = BTreeMap<String, Native>;
type Library = BTreeMap<String, Members>;

pub(crate) fn label(identity: &str) -> &str {
    identity
        .rsplit_once("::")
        .map_or(identity, |(_, name)| name)
}

fn declare(names: &[&str]) -> impl Iterator<Item = (String, Native)> {
    names.iter().map(|&id| {
        let declaration = Native::Declaration(Box::new(id.to_owned()));
        (label(id).to_owned(), declaration)
    })
}

fn library() -> &'static Library {
    static INDEX: OnceLock<Library> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut index = Library::new();
        index.insert("host".into(), declare(HOST).collect());
        for &(group, names) in HOMES {
            let ns = format!("std::{group}");
            let mut exports: Members = declare(names).collect();
            let bundle = BUNDLES
                .iter()
                .find(|b| b.0 == group)
                .map_or(&[][..], |b| b.1);
            if group == "types" {
                for i in 1..=64 {
                    exports.extend(declare(&[&format!("UInt{i}"), &format!("Int{i}")]));
                }
            }
            if group == "prelude" {
                exports.extend(declare(bundle));
            } else if group != "types" {
                let prelude = format!("{ns}::prelude");
                let mut opened = exports.clone();
                opened.extend(declare(bundle));
                index.insert(prelude.clone(), opened);
                exports.insert("prelude".into(), Native::Namespace(prelude.into()));
            }
            index
                .entry("std".into())
                .or_default()
                .insert(group.into(), Native::Namespace(ns.clone().into()));
            index.insert(ns, exports);
        }
        index
    })
}

pub fn members(namespace: &str) -> Option<&'static BTreeMap<String, Native>> {
    library().get(namespace)
}

pub fn resolve(namespace: &str, name: &str) -> Option<Native> {
    members(namespace)?.get(name).cloned()
}

/// The namespace that declares a name.
pub fn home(name: &str) -> Option<&'static str> {
    let (group, _) = HOMES.iter().find(|(_, names)| names.contains(&name))?;
    library()
        .keys()
        .find(|ns| ns.strip_prefix("std::") == Some(group))
        .map(String::as_str)
}

/// Where to import a name that is missing from the scope.
pub fn source(name: &str) -> Option<&'static str> {
    if resolve("std::prelude", name).is_some() {
        return Some("std::prelude");
    }
    home(name)
}

pub fn is_type(name: &str) -> bool {
    members("std::types").is_some_and(|ns| ns.contains_key(name))
}

pub fn is_builtin(name: &str) -> bool {
    let key = label(name);
    library()
        .values()
        .any(|ns| matches!(ns.get(key), Some(Native::Declaration(id)) if id.as_str() == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_map_has_a_distinct_identity_from_collection_map() {
        let live = Native::Declaration(Box::new("live::map".into()));
        let collection = Native::Declaration(Box::new("map".into()));
        for path in ["std::live", "std::live::prelude"] {
            assert_eq!(resolve(path, "map"), Some(live.clone()));
        }
        for path in ["std::collections", "std::prelude", "std::rdf::prelude"] {
            assert_eq!(resolve(path, "map"), Some(collection.clone()));
        }
        assert!(is_builtin("live::map"));
        assert_eq!(home("live::map"), Some("std::live"));
        assert_eq!(home("map"), Some("std::collections"));
        assert_eq!(source("map"), Some("std::prelude"));
    }

    #[test]
    fn every_name_has_one_home() {
        let mut homes = BTreeMap::new();
        for (group, names) in HOMES {
            for name in *names {
                let before = homes.insert(name, group);
                assert_eq!(before, None, "{name} is declared twice");
            }
        }
        for (group, names) in BUNDLES {
            for name in *names {
                let home = homes
                    .get(name)
                    .unwrap_or_else(|| panic!("{name} has no home"));
                assert_ne!(home, &group, "{name} is already part of {group}");
            }
        }
        for name in HOST {
            assert!(homes.contains_key(name), "{name} has no home");
        }
        assert_eq!(home("exp"), Some("std::math"));
        assert_eq!(source("sum"), Some("std::prelude"));
        for name in ["subscribe", "start"] {
            assert_eq!(source(name), Some("std::live"));
            assert!(resolve("std::prelude", name).is_none());
        }
        assert!(resolve("std::nn", "exp").is_none());
        assert!(resolve("std::nn::prelude", "exp").is_some());
    }
}
