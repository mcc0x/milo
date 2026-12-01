'use client';

import {useRef, useState} from 'react';
import {useSession} from './session';
import type {HostState, RexVersion, TransferGroup, TransferPreview, TransferScope} from './session-state';
import './hosts.css';

const openCommand = 'milo web --host LABEL';
const groups: readonly (readonly [TransferGroup, string, string])[] = [
  ['appearance', 'Appearance', 'Icons and change marks'],
  ['workflow', 'Workflow', 'Project following and outline filters'],
  ['usage', 'Usage display', 'Which tools show, and figure size'],
  ['layout', 'Layout', 'Panes, side, order and proportions'],
];
const scopes: readonly (readonly [TransferScope, string])[] = [
  ['global', 'Global defaults'], ['worktree', 'This worktree'], ['all', 'Both'],
];

const compatibilityLabels = {
  checked: 'API in range', newer: 'API in range', older: 'API below baseline', command_differs: 'Versions differ',
  minimum_newer: 'API above baseline', unknown: 'Range unknown',
};
const viewerLabels = {
  here: 'A Rex app is open on this computer.',
  elsewhere: 'Rex apps are connected from another device only.',
  nobody: 'No Rex app is connected.',
};

function apiRange({api: max, api_min: min}: RexVersion) {
  if (max == null) return min == null ? 'API range not reported' : `API ${min} (maximum not reported)`;
  if (min == null) return `API ${max} (minimum not reported)`;
  if (min === max) return `API ${max}`;
  return `API ${min}–${max}${min > max ? ' (invalid range)' : ''}`;
}

function commandReport({rex, rex_command, rex_command_status}: HostState) {
  const command = rex?.command ?? rex_command;
  if (!command) {
    if (rex_command_status === 'missing') return 'Rex command: not found on PATH.';
    if (rex_command_status === 'unavailable') return 'Rex command: version and API unavailable.';
    return null;
  }
  if (rex && command.version != null && command.version === rex.version && command.api != null
      && command.api === rex.api && command.api_min === rex.api_min) {
    return 'Rex command: same reported version and API.';
  }
  return `Rex command: ${command.version ?? 'version not reported'} · ${apiRange(command)}`;
}

/** Which computer these settings belong to, and whether its Rex is one Milo was checked with. */
export function HostSummary({host, headingId}: {host: HostState; headingId: string}) {
  const rex = host.rex;
  const commandDetail = commandReport(host);
  return (
    <div className="host-summary" role="group" aria-labelledby={headingId}>
      <span className="host-mark" aria-hidden="true">
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
          <rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8m-4-4v4"/>
        </svg>
      </span>
      <div className="setting-info">
        <span className="setting-label" id="host-name">{host.name}</span>
        <span className="setting-detail" id="host-rex">
          {rex ? `Rex ${rex.version ?? 'version not reported'} · ${apiRange(rex)} · ${rex.host_id ? `host ${rex.host_id}` : 'host ID not reported'}` : host.rex_unsupported ?? 'No Rex server answered. The panes work without it.'}
        </span>
        {rex ? <span className="setting-detail" id="host-note">Checked with API {rex.checked_api}. {rex.note}</span> : null}
        {commandDetail ? <span className="setting-detail">{commandDetail}</span> : null}
        {rex?.build_warning ? <span className="setting-detail">{rex.build_warning}</span> : null}
        {rex?.viewers ? <span className="setting-detail">{viewerLabels[rex.viewers]}</span> : null}
        {host.forwarded ? <span className="setting-detail">You opened these settings from another computer, through a Rex forward.</span> : null}
      </div>
      {rex ? <span className="integration-state" id="host-compatibility" data-state={rex.warning ? 'warning' : rex.compatibility === 'unknown' ? 'unavailable' : 'on'}>
        {rex.build_warning ? compatibilityLabels.command_differs : compatibilityLabels[rex.compatibility]}</span> : null}
    </div>
  );
}

function OtherHost() {
  const {notify} = useSession();
  return (
    <section aria-labelledby="hosts-open-title" className="host-section">
      <h3 id="hosts-open-title" className="setting-subheading">Open another host’s settings</h3>
      <p className="setting-detail">
        Run this on the computer you are using. <code>LABEL</code> is the host’s name in <code>rex hosts</code>. Milo
        starts its editor on that host and carries it here through a Rex forward on <code>127.0.0.1</code>. Choosing
        Done, or pressing <kbd>Ctrl</kbd>‑<kbd>C</kbd>, closes the editor and the forward.
      </p>
      <div className="host-command">
        <code id="host-command">{openCommand}</code>
        <button type="button" className="button secondary" id="host-command-copy" onClick={() => {
          navigator.clipboard.writeText(openCommand).then(() => notify('Command copied.'), () => notify('Could not copy. Select the command instead.', true));
        }}>Copy</button>
      </div>
    </section>
  );
}

function Export() {
  const {state, readTransfer, notify} = useSession();
  const [chosen, setChosen] = useState<readonly TransferGroup[]>([]);
  const [scope, setScope] = useState<TransferScope>('global');
  const [bundle, setBundle] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const output = useRef<HTMLTextAreaElement>(null);
  const selection = useRef(0);
  const hasWorktree = Boolean(state.context.worktree);

  function invalidateExport() {
    selection.current += 1;
    setBundle('');
    setError('');
  }

  async function create() {
    const requested = selection.current;
    setBusy(true);
    setError('');
    try {
      const result = await readTransfer<{bundle: string}>({action: 'export', groups: [...chosen], scope});
      if (selection.current !== requested) return;
      setBundle(result.bundle);
      requestAnimationFrame(() => {
        if (selection.current === requested) output.current?.focus();
      });
    } catch (reason) {
      if (selection.current !== requested) return;
      setBundle('');
      setError((reason as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-labelledby="hosts-export-title" className="host-section">
      <h3 id="hosts-export-title" className="setting-subheading">Export from this host</h3>
      <p className="setting-detail">
        Choose what to put in the file. Tokens, alert destinations, accounts, integrations and state are never
        included; set those up on each host.
      </p>
      <fieldset className="host-choices">
        <legend className="sr-only">Settings to export</legend>
        {groups.map(([key, label, detail]) => (
          <label key={key} className="host-choice">
            <input type="checkbox" id={`export-${key}`} checked={chosen.includes(key)} onChange={event => {
              invalidateExport();
              setChosen(event.currentTarget.checked ? [...chosen, key] : chosen.filter(group => group !== key));
            }}/>
            <span><span className="setting-label">{label}</span><span className="setting-detail">{detail}</span></span>
          </label>
        ))}
      </fieldset>
      <div className="setting">
        <div className="setting-info"><span className="setting-label" id="export-scope-label">From</span></div>
        <fieldset className="choice-strip" aria-labelledby="export-scope-label">
          {scopes.map(([key, label]) => (
            <label key={key}>
              <input type="radio" name="export-scope" id={`export-scope-${key}`} checked={scope === key}
                disabled={key !== 'global' && !hasWorktree} onChange={() => { invalidateExport(); setScope(key); }}/>
              <span>{label}</span>
            </label>
          ))}
        </fieldset>
      </div>
      <div className="button-row">
        <button type="button" className="button primary" id="export-create" disabled={!chosen.length || busy}
          onClick={() => { void create(); }}>Create bundle</button>
        <button type="button" className="button secondary" id="export-copy" hidden={!bundle} onClick={() => {
          navigator.clipboard.writeText(bundle).then(() => notify('Bundle copied. Paste it into Import on the other host.'),
            () => notify('Could not copy. Select the text instead.', true));
        }}>Copy bundle</button>
      </div>
      <p className="host-error" id="export-error" role="alert">{error}</p>
      <textarea ref={output} id="export-bundle" className="host-bundle" readOnly hidden={!bundle} value={bundle} rows={8}
        aria-label="Exported settings bundle" spellCheck={false}/>
    </section>
  );
}

function Preview({preview, worktree, here, busy, mapHere}: {
  preview: TransferPreview;
  worktree: string | null;
  here: string | null;
  busy: boolean;
  mapHere: (project: string | null) => void;
}) {
  const worktreeName = worktree?.split('/').filter(Boolean).at(-1);
  return (
    <div id="import-preview" className="host-preview" role="group" aria-label="What this import changes">
      {preview.sections.map((section, index) => (
        <div key={index} className="host-preview-section" data-kind={section.kind}>
          <h4>
            {section.project === null ? 'Global defaults' : `Project ${section.project}`}
            {section.kind === 'worktree' ? <span className="setting-detail" title={section.path ?? undefined}>
              → {section.path?.split('/').filter(Boolean).at(-1)} ({section.why})</span> : null}
          </h4>
          {section.kind === 'unmapped' ? (
            <p className="setting-detail">
              Not applied: no worktree here starts from the same commit.
              {worktree && section.project !== null ? (
                <button type="button" className="button text-button" data-map={section.project} disabled={busy}
                  onClick={() => mapHere(section.project)}>Apply to {worktreeName}</button>
              ) : ' Open Settings from the matching worktree to choose it.'}
            </p>
          ) : (
            <>
              {section.rows.length ? (
                <table>
                  <thead><tr><th scope="col">Setting</th><th scope="col">Now</th><th scope="col">After import</th></tr></thead>
                  <tbody>
                    {section.rows.map(row => (
                      <tr key={row.label}><th scope="row">{row.label}</th><td>{row.from}</td><td>{row.to}</td></tr>
                    ))}
                  </tbody>
                </table>
              ) : null}
              {section.unchanged ? <p className="setting-detail">
                {section.unchanged === 1 ? '1 setting already matches.' : `${section.unchanged} settings already match.`}</p> : null}
              {section.kind === 'worktree' && section.project !== null && here === section.project ? (
                <p className="setting-detail">Chosen by you.
                  <button type="button" className="button text-button" disabled={busy} onClick={() => mapHere(null)}>Don’t apply</button></p>
              ) : null}
            </>
          )}
          {section.skipped.map(item => <p key={item} className="setting-detail">Left out: {item}</p>)}
        </div>
      ))}
    </div>
  );
}

/** After a keyboard action removes its own button, land on a stable target unless the user has moved on. */
function keepFocus(trigger: Element | null, target: HTMLElement | null) {
  const active = document.activeElement;
  if (active && active !== trigger && active !== document.body && active.id !== 'settings-panel') return;
  target?.focus();
}

function Import() {
  const {state, readTransfer, writeTransfer, hasUnsavedChanges, running} = useSession();
  const [text, setText] = useState('');
  const [here, setHere] = useState<string | null>(null);
  const [preview, setPreview] = useState<TransferPreview | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [applying, setApplying] = useState(false);
  const previewButton = useRef<HTMLButtonElement>(null);
  const bundleField = useRef<HTMLTextAreaElement>(null);
  const request = useRef(0);
  const changes = preview?.changes ?? 0;

  async function look(bundle: string, project: string | null) {
    if (busy) return;
    const mine = ++request.current;
    setBusy(true);
    setError('');
    try {
      const result = await readTransfer<TransferPreview>({action: 'preview', bundle, here: project});
      if (request.current !== mine) return;
      setPreview(result);
      setHere(project);
    } catch (reason) {
      if (request.current !== mine) return;
      setPreview(null);
      setError((reason as Error).message);
    } finally {
      if (request.current === mine) setBusy(false);
    }
  }

  async function apply() {
    if (!preview) return;
    const trigger = document.activeElement;
    setBusy(true);
    setApplying(true);
    const failure = await writeTransfer({action: 'apply', bundle: text, here, basis: preview.basis});
    setApplying(false);
    setBusy(false);
    setError(failure);
    setPreview(null);
    if (!failure) {
      setText('');
      setHere(null);
    }
    keepFocus(trigger, failure ? previewButton.current : bundleField.current);
  }

  return (
    <section aria-labelledby="hosts-import-title" className="host-section">
      <h3 id="hosts-import-title" className="setting-subheading">Import to this host</h3>
      <label className="setting-detail" htmlFor="import-bundle">
        Paste a bundle exported on another host. Preview shows every change before anything is saved.
      </label>
      <textarea ref={bundleField} id="import-bundle" className="host-bundle" rows={6} value={text} spellCheck={false}
        readOnly={applying} placeholder="milo-settings 1" onChange={event => {
          request.current += 1;
          setBusy(false);
          setText(event.currentTarget.value);
          setPreview(null);
          setHere(null);
          setError('');
        }}/>
      <div className="button-row">
        <button ref={previewButton} type="button" className="button secondary" id="import-preview-button"
          disabled={!text.trim()} aria-disabled={busy || undefined}
          onClick={() => { void look(text, null); }}>Preview</button>
        <button type="button" className="button primary" id="import-apply" hidden={!preview}
          disabled={busy || running || hasUnsavedChanges || !changes} onClick={() => { void apply(); }}>
          {changes === 1 ? 'Import 1 setting' : `Import ${changes} settings`}
        </button>
      </div>
      {preview && hasUnsavedChanges ? <p className="setting-detail">Save or discard your unsaved changes before importing.</p> : null}
      <p className={preview && !changes ? 'setting-detail' : 'sr-only'} id="import-nothing" role="status">
        {preview ? changes === 0 ? 'Nothing to change: this host already has these settings.'
          : changes === 1 ? 'Preview ready. 1 setting would change.' : `Preview ready. ${changes} settings would change.`
          : ''}
      </p>
      <p className="host-error" id="import-error" role="alert">{error}</p>
      {preview ? <Preview preview={preview} worktree={state.context.worktree} here={here} busy={busy}
        mapHere={project => {
          // The clicked mapping control is replaced by the result.
          previewButton.current?.focus();
          void look(text, project);
        }}/> : null}
    </section>
  );
}

function Undo() {
  const {state, writeTransfer, confirm, notify, hasUnsavedChanges, running} = useSession();
  if (!state.transfer.undo) return null;
  return (
    <div className="setting" id="import-undo-row">
      <div className="setting-info">
        <span className="setting-label">Last import</span>
        <span className="setting-detail" id="import-undo-detail">
          Puts back what the import replaced, unless a setting it changed has been changed again.
        </span>
      </div>
      <button type="button" className="button secondary" id="import-undo" aria-describedby="import-undo-detail"
        disabled={running || hasUnsavedChanges} onClick={() => {
          confirm('Take back the last import?', 'The settings it replaced on this host come back. Other hosts are not changed.',
            'Undo import', () => {
              const trigger = document.activeElement;
              void writeTransfer({action: 'undo'}).then(failure => {
                if (failure) notify(failure, true);
                keepFocus(trigger, document.getElementById(failure ? 'import-undo' : 'hosts-copy-title'));
              });
            });
        }}>Undo import</button>
    </div>
  );
}

export default function Hosts() {
  const {state} = useSession();
  return (
    <div className="hosts">
      <header className="integration-heading"><h2 id="hosts-title" tabIndex={-1}>Hosts</h2></header>
      {state.host ? (
        <section aria-labelledby="hosts-this-title" className="host-section">
          <h3 id="hosts-this-title" className="setting-subheading">This host</h3>
          <HostSummary host={state.host} headingId="hosts-this-title"/>
        </section>
      ) : null}
      <OtherHost/>
      <section aria-labelledby="hosts-copy-title" className="host-section">
        <h3 id="hosts-copy-title" className="setting-subheading" tabIndex={-1}>Copy settings between hosts</h3>
        <p className="setting-detail">
          Each host keeps its own settings. To make another host match, export a bundle here and import it there,
          or the other way round.
        </p>
        <Undo/>
      </section>
      <Export/>
      <Import/>
    </div>
  );
}
