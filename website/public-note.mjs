// Translate repository shorthand at the boundary where engineering notes
// enter the book. Keep diagnostic identifiers (M001) and hardware names.
const topics = {
  M1: 'query',
  M2: 'dataset',
  M3: 'module',
  M4: 'reasoning',
  M5: 'expression',
  M6: 'exchange',
  M7: 'linear algebra',
  M8: 'neural',
  M9: 'interactive views',
  M10: 'discovery',
  M11: 'live policy',
  M12: 'execution',
  M13: 'representation',
  M15: 'accelerator',
}

export function publicNote(source) {
  return source
    // Private sibling checkouts and runner instructions belong in the repository.
    .split(/\n(?=## )/)
    .filter((section) => !/^## (Offline sibling integration|Continuous Ebobo investigator)\n/.test(section))
    .join('\n')
    .replace(' · [Roadmap](ROADMAP.md)', '')
    .replace('asynchronous steering roadmap', 'asynchronous steering plan')
    .replace('progress milestones inside a kernel', 'intermediate steps inside a kernel')
    .replace('same M2 Pro', 'same Apple M2 Pro')
    .replace('compared to M2.', 'compared to the prior recorder.')
    .replace('119.46 ms on M2,', '119.46 ms on the reference build,')
    .replace('85.52% vs M2)', '85.52% vs the reference build)')
    .replace(/The \[roadmap\].*\nnumerical execution and later integrations\./, '')
    .replace('remain on the [roadmap](../ROADMAP.md)', 'are outside this module profile')
    .replaceAll('#what-runs-in-m1', '#local-query-scope')
    .replaceAll('#m11-live-policies', '#live-policies')
    .replace('What runs in M1', 'Local query scope')
    .replace('One policy across M11–M15', 'One policy from query to device')
    .replace(
      /^(#+ )M\d+(?:–M\d+)? (?:· )?(.)/gm,
      (_, prefix, first) => prefix + first.toUpperCase(),
    )
    .replace(/\bM\d+ · /g, '')
    .replace(/ in M[34]$/gm, '')
    .replaceAll(/\b(M\d+) guide\b/g, (label, id) => (topics[id] ? topics[id] + ' guide' : label))
    .replace("M1's single", 'The single')
    .replace('shared with M1', 'shared with the query engine')
    .replace('outside M1.', 'outside this query profile.')
    .replace('Meaning in M3', 'Meaning')
    .replace('an M2\ndataset', 'a dataset')
    .replace('an M6 journal', 'a journal')
    .replace('[M1]', '[queries]')
    .replace('[M4]', '[Reasoning]')
    .replace('[M5]', '[The solver]')
    .replace('and [Reasoning]', 'and [reasoning]')
    .replace('[M11]', '[Live eligibility]')
    .replace('outside M4.', 'outside this type checker.')
    .replace('For M1', 'For local queries')
    .replace('M1 uses', 'The query engine uses')
    .replace('M8 connects', 'The neural runtime connects')
    .replace('outside M8.', 'outside this CPU profile.')
    .replace('M8 bounds', 'The protocol bounds')
    .replace('M10\nmakes', 'The discovery engine makes')
    .replace('gitlink at M9', 'gitlink')
    .replace('M16 separates', 'The kernel separates')
    .replace('M16 replayed', 'The kernel replayed')
    .replace('M18 moves', 'Ebo expresses')
    .replace('into ordinary, importable', 'in ordinary, importable')
    .replace(
      /For an existing checkout, see \[moving to Ebo\].*\nopening an older journal or sending packets to an older peer\./,
      '',
    )
    .replace('the [M21](binary.md) tensors', 'the [binary tensors](binary.md)')
    .replace('pre-M9 reader', 'version 1 reader')
    .replace('M1 implementation contract', 'Query implementation contract')
    .replace('[M28]', '[higher-order differentiation]')
    .replace('[M45]', '[the incremental task count example]')
    .replace('M27 boundaries', 'first-order differentiation limits')
    .replace('M3 contract', 'module contract')
    .replace('M1 contract', 'query contract')
    .replace('M3 views', 'Module views')
    .replace('M1 IRI', 'IRI')
    .replace('M12\ncontract', 'execution contract')
    .replace('M7\nreference', 'reference')
    .replace('M4\nmaterialized', 'materialized')
    .replace('M5\nrow', 'row')
    .replace('M6\ncompare-and-append', 'compare-and-append')
    .replace('M8\nfull evaluation', 'full evaluation')
    .replace(/(?<!Apple )\bM(?:[1-9]|1[0-9]|2[0-3]) (?=[a-z])/g, '')
}
