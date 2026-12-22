// Stable page keys double as public URLs. Guide links use these filenames
// directly. Engineering notes retain all their original heading anchors.
export const shelves = {
  'Learn Ebo': {
    overview: 'Find your path',
    intro: 'Your first query',
    data: 'Facts and graphs',
    patterns: 'Matching and joins',
    review: 'Explain a decision',
    labs: 'Practice with small edits',
  },
  Language: {
    expressions: 'Values and functions',
    modules: 'Names and modules',
    reasoning: 'Types and inference',
    validation: 'Validate with SHACL',
    solving: 'Reduce and solve',
    logic: 'Rules and evidence',
  },
  'Build with Ebo': {
    exchange: 'Track changes',
    interactive: 'Views and actions',
    live: 'Rank a shortlist',
    planning: 'Linear algebra',
    neural: 'Neural messages',
    accelerator: 'Training and devices',
    transformers: 'Transformer programs',
    binary: 'Bytes and tensors',
    skills: 'Package a skill',
    packing: 'Lookup tables',
  },
  'Inside the compiler': {
    proofs: 'Replay a proof',
    'self-hosting': 'Analyze Ebo in Ebo',
    'verified-compiler': 'Compile a scalar',
    'rule-discovery': 'Discover a rule',
    'checked-discovery': 'Discover a summary',
    representation: 'Choose an index',
    execution: 'Run a plan',
    distributed: 'Distribute a query',
  },
  'Why Ebo works this way': {
    'why-data': 'Facts and identity',
    'why-code': 'Syntax and scope',
    'why-evidence': 'Evidence and uncertainty',
    'why-runtime': 'Execution and trust',
    'why-models': 'Models and costs',
  },
  Research: {
    foundations: 'Substitution',
    discovery: 'Observations and rank',
    composition: 'Learning a merge',
  },
  Reference: {
    examples: 'Example library',
    visuals: 'Visual guide',
    install: 'Setup and editor',
    syntax: 'Syntax at a glance',
    functions: 'Built-in functions',
    cli: 'Command line',
    errors: 'Troubleshooting',
    glossary: 'Glossary',
  },
  Project: {
    architecture: 'Architecture',
    roadmap: 'Roadmap',
    migration: 'Move to Ebo',
  },
}
export const notes = {
  overview: 'README.md',
  examples: 'examples/README.md',
  roadmap: 'ROADMAP.md',
}
// For every chapter, the primary next turn is a deliberate choice. End
// of a shelf branches back into the book, not into an unrelated section.
export const turns = {
  labs: 'expressions',
  logic: 'proofs',
  packing: 'checked-discovery',
  distributed: 'foundations',
  'why-models': 'composition',
  composition: 'examples',
  examples: 'visuals',
  visuals: 'labs',
  install: 'cli',
  syntax: 'functions',
  functions: 'examples',
  cli: 'errors',
  errors: 'examples',
  glossary: 'syntax',
  migration: 'install',
}
export const pages = () =>
  Object.entries(shelves).flatMap(([shelf, links]) =>
    Object.entries(links).map(([key, label], i, all) => ({
      key,
      label,
      shelf,
      step: i + 1,
      total: all.length,
      prev: all[i - 1]?.[0],
      next: turns[key] || all[i + 1]?.[0],
    })),
  )
