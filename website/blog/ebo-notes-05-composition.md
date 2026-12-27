---
title: Why walk nine steps to push a box once?
date: 2026-12-27
summary: A warehouse replay, a hidden rule about chains of objects, and a second investigator that retrieved a skill from Ebonest.
---

The goal is one square to the left and two squares above the crate. You can see both of them. How long before you can move the crate at all?

<figure class="plot" id="route">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="route0" type="radio" name="route" checked>Start</label>
<label><input id="route1" type="radio" name="route">Step 9</label>
<label><input id="route2" type="radio" name="route">Step 10</label>
<label><input id="route3" type="radio" name="route">Step 12</label>
<label><input id="route4" type="radio" name="route">Step 14</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 178" width="284" height="178" role="img" aria-label="Warehouse at step 0">
<rect x="61" y="8" width="162" height="162" rx="5" fill="var(--line)" opacity="1"/>
<rect x="63" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<circle cx="110" cy="57" r="13" stroke="var(--series-4)" fill="none" stroke-width="2.5"/>
<rect x="132" y="111" width="20" height="20" rx="3" fill="var(--series-2)" opacity="1"/>
<circle cx="174" cy="25" r="8" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 143" width="284" height="143" role="img" aria-label="Route after 0 actions">
<text x="6" y="21" font-size="19" font-weight="500" fill="var(--ink)" text-anchor="start">Reach the far side</text>
<text x="19" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="57" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="95" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="133" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="171" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="209" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="247" y="59" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">→</text>
<text x="19" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">→</text>
<text x="57" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="95" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="133" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="171" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="209" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="247" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="6" y="132" font-size="14" font-weight="500" fill="var(--series-3)" text-anchor="start">Blue walks</text>
<text x="142" y="132" font-size="14" font-weight="500" fill="var(--series-2)" text-anchor="start">Orange pushes</text>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 178" width="284" height="178" role="img" aria-label="Warehouse at step 9">
<rect x="61" y="8" width="162" height="162" rx="5" fill="var(--line)" opacity="1"/>
<rect x="63" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<circle cx="110" cy="57" r="13" stroke="var(--series-4)" fill="none" stroke-width="2.5"/>
<rect x="132" y="111" width="20" height="20" rx="3" fill="var(--series-2)" opacity="1"/>
<circle cx="174" cy="121" r="8" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 143" width="284" height="143" role="img" aria-label="Route after 9 actions">
<text x="6" y="21" font-size="19" font-weight="500" fill="var(--ink)" text-anchor="start">Ready to push west</text>
<text x="19" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="57" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="95" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="133" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="171" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="209" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="247" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="19" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="57" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↑</text>
<text x="95" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="133" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="171" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="209" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="247" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="6" y="132" font-size="14" font-weight="500" fill="var(--series-3)" text-anchor="start">Blue walks</text>
<text x="142" y="132" font-size="14" font-weight="500" fill="var(--series-2)" text-anchor="start">Orange pushes</text>
</svg>
</div>
</div>
<div class="state s2">
<div class="research-panels">
<svg viewBox="0 0 284 178" width="284" height="178" role="img" aria-label="Warehouse at step 10">
<rect x="61" y="8" width="162" height="162" rx="5" fill="var(--line)" opacity="1"/>
<rect x="63" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<circle cx="110" cy="57" r="13" stroke="var(--series-4)" fill="none" stroke-width="2.5"/>
<rect x="100" y="111" width="20" height="20" rx="3" fill="var(--series-2)" opacity="1"/>
<circle cx="142" cy="121" r="8" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 143" width="284" height="143" role="img" aria-label="Route after 10 actions">
<text x="6" y="21" font-size="19" font-weight="500" fill="var(--ink)" text-anchor="start">One push west</text>
<text x="19" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="57" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="95" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="133" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="171" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="209" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="247" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="19" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="57" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↑</text>
<text x="95" y="93" font-size="23" font-weight="650" fill="var(--series-2)" text-anchor="middle">←</text>
<text x="133" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↓</text>
<text x="171" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">←</text>
<text x="209" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="247" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="6" y="132" font-size="14" font-weight="500" fill="var(--series-3)" text-anchor="start">Blue walks</text>
<text x="142" y="132" font-size="14" font-weight="500" fill="var(--series-2)" text-anchor="start">Orange pushes</text>
</svg>
</div>
</div>
<div class="state s3">
<div class="research-panels">
<svg viewBox="0 0 284 178" width="284" height="178" role="img" aria-label="Warehouse at step 12">
<rect x="61" y="8" width="162" height="162" rx="5" fill="var(--line)" opacity="1"/>
<rect x="63" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<circle cx="110" cy="57" r="13" stroke="var(--series-4)" fill="none" stroke-width="2.5"/>
<rect x="100" y="111" width="20" height="20" rx="3" fill="var(--series-2)" opacity="1"/>
<circle cx="110" cy="153" r="8" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 143" width="284" height="143" role="img" aria-label="Route after 12 actions">
<text x="6" y="21" font-size="19" font-weight="500" fill="var(--ink)" text-anchor="start">Walk around the corner</text>
<text x="19" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="57" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="95" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="133" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="171" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="209" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="247" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="19" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="57" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↑</text>
<text x="95" y="93" font-size="23" font-weight="650" fill="var(--series-2)" text-anchor="middle">←</text>
<text x="133" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="171" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="209" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="247" y="93" font-size="23" font-weight="650" fill="var(--line)" text-anchor="middle">↑</text>
<text x="6" y="132" font-size="14" font-weight="500" fill="var(--series-3)" text-anchor="start">Blue walks</text>
<text x="142" y="132" font-size="14" font-weight="500" fill="var(--series-2)" text-anchor="start">Orange pushes</text>
</svg>
</div>
</div>
<div class="state s4">
<div class="research-panels">
<svg viewBox="0 0 284 178" width="284" height="178" role="img" aria-label="Warehouse at step 14">
<rect x="61" y="8" width="162" height="162" rx="5" fill="var(--line)" opacity="1"/>
<rect x="63" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="63" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="95" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="127" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="106" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="159" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="10" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="42" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="74" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<rect x="191" y="138" width="30" height="30" rx="2" fill="var(--paper)" opacity="1"/>
<circle cx="110" cy="57" r="13" stroke="var(--series-4)" fill="none" stroke-width="2.5"/>
<rect x="100" y="47" width="20" height="20" rx="3" fill="var(--series-2)" opacity="1"/>
<circle cx="110" cy="89" r="8" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 143" width="284" height="143" role="img" aria-label="Route after 14 actions">
<text x="6" y="21" font-size="19" font-weight="500" fill="var(--ink)" text-anchor="start">Two pushes north</text>
<text x="19" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="57" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="95" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="133" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="171" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="209" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="247" y="59" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="19" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">→</text>
<text x="57" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↑</text>
<text x="95" y="93" font-size="23" font-weight="650" fill="var(--series-2)" text-anchor="middle">←</text>
<text x="133" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">↓</text>
<text x="171" y="93" font-size="23" font-weight="650" fill="var(--series-3)" text-anchor="middle">←</text>
<text x="209" y="93" font-size="23" font-weight="650" fill="var(--series-2)" text-anchor="middle">↑</text>
<text x="247" y="93" font-size="23" font-weight="650" fill="var(--series-2)" text-anchor="middle">↑</text>
<text x="6" y="132" font-size="14" font-weight="500" fill="var(--series-3)" text-anchor="start">Blue walks</text>
<text x="142" y="132" font-size="14" font-weight="500" fill="var(--series-2)" text-anchor="start">Orange pushes</text>
</svg>
</div>
</div>
<figcaption>A recorded synthetic Sokoban solution. The blue player must push the orange crate onto the green ring. Jump between steps. The arrows show the moves already made.</figcaption>
</figure>

In the recorded solution, nine steps. The player walks straight across the goal, continues down to the bottom of the warehouse and comes back up on the far side of the crate. Now the first push is possible. A second detour puts the player below it for the last two pushes.

## Can we learn the two moves separately?

I’m using Sokoban to see how Ebobo, the learning system I’m building, can combine separately acquired operations. In Sokoban a player walks around a warehouse and pushes crates onto goals. A useful walk can take you away from a goal because the only way to push a crate east is to get to its west. A program that understands pushing alone can spend a long time admiring the wrong side of a box.

We trained two four-parameter neural gates from 192 observed simulator transitions. One estimates when walking applies, the other when pushing applies. Changes between boards supplied the patterns of cells to update. We supplied the wiring and a breadth-first search that could try sequences of those operations.

On twelve fresh synthetic development layouts the walking-only and pushing-only systems each proposed zero complete routes. Together they solved all twelve. A second implementation checked every one of the 113 executed moves. A joint seven-parameter model and an exact reference also solved all twelve in 113 moves. Splitting the skill made its parts available for reuse. It bought us no advantage on this score.

### Who connected the parts?

We did. Next we let a program build a graph by filling missing inputs with compatible operations. It can start at “combine two decisions” and work backwards to find something that produces each one.

A six-parameter ranker learned from 24 evaluated constructions across six development groups. With a budget of two completed proposals, the untrained ranker failed both a document-derived numerical task and a game task. The fitted ranker found a working composition first on each. A simple rule that favoured branching also solved both, using two attempts on the document and one on the game. Everyone still explored the same small spaces of partial graphs.

What if the library only knows how to take the left decision, the right decision, or either, and the task requires both? A tiny neural operator learned the missing behaviour from all four binary pairs. That exhausts this particular universe.

### Agreement is a dangerous stopping rule

What if every explanation misses the same thing? On synthetic push chains, a learned observation selector got 25 of 36 predictions right after 16 observations. We let a richer family challenge unanimous answers. The frozen selector reached 36 of 36 at a cost of 36 observations. A deterministic controller tied it.

In a separate PushWorld experiment the investigator faced a surprisingly practical difficulty. Two surviving rules disagreed about long chains of objects. One stopped expanding contacts after three layers. The other kept adding anything touched by an already moving object until the set stopped changing. All immediately available tests gave the same answer.

We extended the search to positions reachable by steps on which both rules agreed. This is a useful trick. You can get somewhere interesting without assuming the very thing you went there to find out.

The investigator chose a route and tried a push. The limited rule predicted a blockage. Five objects moved. Three informative probes had cost sixteen real actions, including the journey to each test. The investigator could now select the second rule from the six we had supplied. On four new geometries it predicted 128 of 128 transitions. The previous consensus got 127 right and declined one. The exact reference got all 128.

```graph Two hypotheses agree near the starting position. Use only moves both predict until the experiment can tell them apart.
digraph {
 a [label="Same prediction here"]; b [label="Reach a longer chain"]; c [label="Stop after three layers\nBlocked"]; d [label="Follow all contacts\nFive move"]; e [label="Five objects moved" class="strong"]
 a -> b; b -> c; b -> d; c -> e [style=dashed label="refuted"]; d -> e [label="consistent"]
}
```

## What should Ebobo remember?

It would be easy to keep a very impressive collection of successful moves. Try applying “move right” to a warehouse with the wall on the other side.

What we wanted here was an operation that takes a board and a direction and returns the next board, or says why it can’t. To reuse it we need to know what counts as a board. Are objects points or shapes? Can two objects overlap? Do we know which object we control?

**Ebonest** is our RDF database. For this experiment we stored the exact program in it alongside the input and output types, scope, version, purpose and verification record. Other skills can refer to frozen neural checkpoints. In a composition the order of the inputs matters just as much as it did for the two occurrences of `x`.

A second investigator already had a different assignment. Move labelled cargo, leave one shipment alone and get back to the dock. Its single-contact model predicted that a push was blocked. The simulator moved the operator and two shipments.

This time Ebobo could ask the registry for a compatible transition, check the returned version and build it into a planner. We deliberately offered it two equally qualified bindings in a separate control. It refused to choose.

The earlier neural components got one of nine outcomes right. The single-contact model got three. With the retrieved operation the planner got all nine, tying a reference given the exact rule. Six routes, two unreachable goals and one malformed board. A separate simulator checked all 56 moves.

The most useful bit of memory in this story may be the failed push. It tells the next investigator exactly what the previous model couldn’t handle.

We’ve started making these contracts explicit in Ebobo. What does a program require? What is it allowed to change? Which evidence qualifies it, and which version do we go back to if it fails? We can check those conditions across a small set of synthetic examples. The common contract still needs to be connected to persistent retrieval. The experiments above used their own registry checks.

For example, we tried supplying a restricted answer label to a program that should only see the source. The shared contract check refused the call. In the same synthetic tests it could reject an incompatible scope or stale version. Testing the shape of a record with dummy identifiers is cheap. Checking a real executable after an independent process has retrieved it is the part I wouldn’t leave out.

### Who curates the library?

If we store every permutation of every function, we’ll soon need a very good search engine to find the three useful ones. We’re experimenting with a curator that tries compatible compositions, checks them on independent examples and keeps a record of refusals. The procedure for choosing what to try is still hand-designed.

In two synthetic arithmetic tasks, Ebobo started with 31 verified graphs. Its first candidate on one task declined an input whose observed answer was 13/64. Ebobo rejected that candidate, exhausted the most recent generation and tried older components. The two new compositions passed 64 held checks between them, including 16 refusals, and another 24 after a cold start. The library grew to 33.

## Can the same method learn the moves of a four-dimensional puzzle?

Consider a cube whose stickers arrive as an ordered list of colours. A turn is an opaque action identifier. We told the investigator to look for permutations of the list. We withheld the geometry and the meaning of the actions.

A single red sticker can be hard to follow in a crowd of red stickers. Try the same turn on several arrangements and each position acquires a history of colours. Once those histories differ, the investigator can match where each one went.

With 36 observed pairs for a 2×2 cube and 48 for a 3×3 it recovered twelve turns on each. A supplied search solved ten new short scrambles per cube. A separate geometric simulator agreed with all 104 predicted intermediate states.

Which stickers always travel together? On the 2×2 the program found eight groups of three. Ignore a few groups and the smaller puzzle gives you a lower bound. If even the easy version takes five moves, don’t bother looking for a four-move solution.

On 36 fixed-corner positions at certified distances of six to fourteen turns, these partial goals cost 104,501 state expansions. A stronger search-only control added afterwards needed 203,940. Both solved every case optimally. Building tables costs work up front, and a fixed choice of groups tied the selection based on earlier examples.

Then we gave the acquisition procedure a fourth dimension. On a simulated 2×2×2×2 puzzle, 144 paired observations recovered 48 transformations and sixteen groups of four stickers. A bounded search solved twelve new scrambles of two to five turns. The acquisition and grouping procedures travelled. The previous planner’s choice of partial goals stayed home.

The transferable part might be a move, a representation or a way to find a representation. I’d like Ebobo to tell me which one it thinks it’s bringing to the next problem.

---

[Ebo research notes](blog-ebo-notes.html) · 5 of 10

[← It fixed 28 mistakes. Which four did it introduce?](blog-ebo-notes-04-repair.html)

[What did the sensor tell you when it said nothing? →](blog-ebo-notes-06-inference.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
