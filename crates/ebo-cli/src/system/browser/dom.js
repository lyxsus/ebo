// Fixed DOM operations only. The host passes action data as a JSON literal.
(action => {
    let nodes;
    try {
        nodes = document.querySelectorAll(action.selector);
    } catch {
        return {error: "InvalidSelector"};
    }
    if (action.op === "query") {
        if (nodes.length > 1000) return {error: "Limit"};
        return {value: Array.from(nodes, n => ({tag: n.localName, text: n.textContent}))};
    }
    if (action.op === "wait") return {value: nodes.length > 0};
    if (!nodes.length) return {error: "NoMatch"};
    if (nodes.length !== 1) return {error: "Ambiguous"};
    const node = nodes[0];
    switch (action.op) {
        case "text": return {value: node.textContent};
        case "html": return {value: node.outerHTML};
        case "attribute": return {value: node.getAttribute(action.name)};
        case "click":
            if (node.disabled || node.matches(":disabled") || typeof node.click !== "function") return {error: "Unsupported"};
            node.click();
            return {value: true};
        case "fill":
            if (node.disabled || node.matches(":disabled") || node.readOnly || !node.matches("textarea, input:not([type]), input[type=text], input[type=search]"))
                return {error: "Unsupported"};
            node.value = action.value;
            node.dispatchEvent(new Event("input", {bubbles: true}));
            node.dispatchEvent(new Event("change", {bubbles: true}));
            return node.value === action.value ? {value: true} : {error: "Rejected"};
        case "element": {
            const r = node.getBoundingClientRect();
            const x = Math.floor(r.left), y = Math.floor(r.top);
            return {value: {x, y, width: Math.ceil(r.right) - x, height: Math.ceil(r.bottom) - y, scale: 1}};
        }
        default: return {error: "Unsupported"};
    }
})
