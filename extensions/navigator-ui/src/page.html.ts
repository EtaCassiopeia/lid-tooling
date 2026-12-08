// The page's DOM skeleton, rendered into document.body by main.ts. Hosts
// serve only a shell that loads the bundle.
//
// The status <select>s and the legend's status row start empty: they are
// filled from the graph's `statuses`.

export const PAGE_HTML = `
  <div id="toolbar">
    <button id="btn-fit">Fit</button>
    <button id="btn-add-seg">+ Segment</button>
    <div class="tb-sep"></div>
    <label>Status
      <select id="filter-status">
        <option value="">All</option>
      </select>
    </label>
    <label>Cluster
      <select id="filter-cluster">
        <option value="">All</option>
      </select>
    </label>
    <label>Search
      <input id="search" type="text" placeholder="segment name…">
    </label>
    <button id="btn-clear" title="Clear search">✕</button>
  </div>

  <div id="main">
    <div id="cy"></div>
    <div id="panel">
      <div class="ph">
        <span class="ph-title" id="panel-title">—</span>
        <button id="btn-edit">✎ Edit</button>
        <button class="btn-focus" id="btn-focus">Focus</button>
        <span class="ph-close" id="panel-close">✕</span>
      </div>
      <div id="mut-banner"></div>
      <div class="pb" id="panel-body"></div>
    </div>
  </div>

  <div id="tooltip"></div>

  <div id="ctxmenu">
    <div class="ctx-item" id="ctx-arrow">Open Arrow Doc</div>
    <div class="ctx-item" id="ctx-spec">Open Spec File</div>
    <div class="ctx-item" id="ctx-lld">Open LLD</div>
    <div class="ctx-item" id="ctx-decisions">Open Decision Doc</div>
    <div class="ctx-sep"></div>
    <div class="ctx-item" id="ctx-copy">Copy Segment ID</div>
  </div>

  <div id="legend">
    <div class="leg-row" id="legend-statuses"></div>
    <div class="leg-row" style="margin-top:3px">
      <span class="sw" style="background:transparent;border:2px solid #F59E0B;border-radius:3px"></span>has drift &nbsp;
      <span class="sw" style="background:transparent;border:2px solid #E07A5F;border-radius:3px"></span>has next
    </div>
  </div>

  <div id="empty">No segments found in docs/arrows/index.yaml</div>

  <div id="add-seg-overlay">
    <div id="add-seg-box">
      <h3>Add Segment</h3>
      <div class="seg-field">
        <label>Segment ID</label>
        <input class="edit-input" id="seg-id-input" placeholder="billing">
      </div>
      <div class="seg-field">
        <label>Status</label>
        <select class="edit-select" id="seg-status-select"></select>
      </div>
      <div class="seg-field">
        <label>Detail path (relative to docs/arrows/)</label>
        <input class="edit-input" id="seg-detail-input" placeholder="billing/core.md">
      </div>
      <div class="seg-field">
        <label>Spec prefix</label>
        <input class="edit-input" id="seg-prefix-input" placeholder="BILLING">
      </div>
      <div class="seg-field">
        <label>Blocks (optional)</label>
        <div class="picker-chips" id="seg-blocks-chips"></div>
        <select class="edit-select" id="seg-blocks-select">
          <option value="">— add segment —</option>
        </select>
      </div>
      <div class="seg-field">
        <label>Children (optional)</label>
        <div class="picker-chips" id="seg-children-chips"></div>
        <select class="edit-select" id="seg-children-select">
          <option value="">— add segment —</option>
        </select>
      </div>
      <div id="seg-add-err"></div>
      <div class="seg-field-row">
        <button class="btn-cancel" id="btn-seg-cancel">Cancel</button>
        <button class="btn-save" id="btn-seg-submit">Add</button>
      </div>
    </div>
  </div>
`;
