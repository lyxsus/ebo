"""Independent Python reference, scoped provenance and revision controls."""
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CLI = ROOT.parents[1] / 'target/debug/ebo'
VERSION = 'integer-and-proof-v1'


def native(name, packet, expect_error=False):
    with tempfile.NamedTemporaryFile(mode='w', suffix='.json') as file:
        json.dump(packet, file)
        file.flush()
        result = subprocess.run([CLI, 'apply', ROOT / 'qualification.ebo', name, '@' + file.name],
                                cwd=ROOT, capture_output=True, text=True)
    if expect_error:
        assert result.returncode != 0, result.stdout
        return
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def node(index, op, deps, value=0):
    return {'id': str(index), 'op': op, 'deps': deps, 'input': op == 'input', 'pure': True, 'value': value}


def reference(nodes, inputs):
    values = []
    for i, node in enumerate(nodes):
        args = [values[j] for j in node['deps']]
        op = node['op']
        if node['input']:
            value = inputs[i]
        elif op == 'add':
            value = sum(args)
        elif op == 'multiply':
            value = args[0] * args[1]
        elif op == 'positive':
            value = args[0] > 0
        elif op == 'proof':
            value = {'answer': any(args), 'witnesses': [i for i, arg in enumerate(args) if arg]}
        else:
            raise ValueError(op)
        values.append(value)
    return values


def qualify():
    nodes = [
        node(0, 'input', [], 3), node(1, 'input', [], 4),
        node(2, 'add', [0, 1]), node(3, 'multiply', [0, 1]),
        node(4, 'add', [2, 3]), node(5, 'input', [], 9), node(6, 'positive', [5]),
        node(7, 'input', [], True), node(8, 'input', [], True), node(9, 'proof', [7, 8]),
    ]
    inputs = {i: n['value'] for i, n in enumerate(nodes) if n['input']}
    packet = {'nodes': nodes, 'version': VERSION}
    prior = native('initial', packet)
    assert prior['values'] == reference(nodes, inputs)
    steps = [
        ([(0, 5), (7, False)], ['2', '3', '4', '9']),
        ([(5, 10)], ['6']),
        ([(5, 10)], []),
        ([(8, False)], ['9']),
        ([(7, True)], ['9']),
        ([(1, 4)], []),
    ]
    receipts = []
    for changes, expected in steps:
        updates = [{'index': index, 'value': value} for index, value in changes]
        result = native('revise', dict(packet, prior=prior, changes=updates))
        inputs.update(changes)
        assert result['values'] == reference(nodes, inputs)
        assert result['evaluated'] == expected
        receipts.append({'evaluated': result['evaluated'], 'changed': result['changed'],
                         'proof': result['values'][9]})
        prior = result
    native('revise', dict(packet, prior=prior, changes=[], version='different'), expect_error=True)
    native('revise', dict(packet, prior=prior, changes=[{'index': 2, 'value': 999}]), expect_error=True)
    native('revise', dict(packet, prior=prior, changes=[{'index': 0, 'value': 1}, {'index': 0, 'value': 2}]), expect_error=True)
    invalid = [dict(n) for n in nodes]
    invalid[2]['deps'] = [2]
    native('initial', {'nodes': invalid, 'version': VERSION}, expect_error=True)
    invalid[2] = dict(nodes[2], pure=False)
    native('initial', {'nodes': invalid, 'version': VERSION}, expect_error=True)
    return {'steps': len(steps), 'full_derived_evaluations': len(steps)*len([n for n in nodes if not n['input']]),
            'incremental_derived_evaluations': sum(len(r['evaluated'])for r in receipts),
            'refusal_controls': 5, 'receipts': receipts}


if __name__ == '__main__':
    print(json.dumps(qualify(), indent=2))
