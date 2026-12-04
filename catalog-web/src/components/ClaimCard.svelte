<script lang="ts">
  import Icon, { type IconName } from './Icon.svelte'
  import Identity from './Identity.svelte'
  import Statements from './Statements.svelte'
  import type { Claim, ClaimKind } from '../lib/haps/claims'
  import type { Role } from '../lib/relationships'
  import { formatDate } from '../lib/names.svelte'

  let { claim, kind }: { claim: Claim; kind: ClaimKind } = $props()

  const LABELS: Record<ClaimKind, { title: string; icon: IconName; tone: string; role: Role; note?: string }> = {
    audit: { title: 'Audit', icon: 'shield', tone: 'positive', role: 'auditor' },
    'self-audit': {
      title: "Publisher's own audit",
      icon: 'shield',
      tone: 'neutral',
      role: 'auditor',
      note: "Haps does not count a publisher's audit of its own release for other people.",
    },
    'local-build': {
      title: 'Local build record',
      icon: 'code',
      tone: 'neutral',
      role: 'auditor',
      note: 'Records a build its signer made locally. It counts only for that signer.',
    },
    'mismatched-build': {
      title: 'Audit of a different build',
      icon: 'info',
      tone: 'neutral',
      role: 'auditor',
      note: "The audited build output does not match this release's files, so Haps does not count it.",
    },
    'unchecked-build': {
      title: 'Build audit',
      icon: 'shield',
      tone: 'neutral',
      role: 'auditor',
      note: 'Waiting for the signed release to check that the audited build matches its files.',
    },
    vouch: {
      title: 'Vouch',
      icon: 'check',
      tone: 'neutral',
      role: 'voucher',
      note: 'A vouch without audit evidence. It does not satisfy the audit requirement.',
    },
    'source-review': {
      title: 'Source review',
      icon: 'code',
      tone: 'neutral',
      role: 'reviewer',
      note: 'Reviewed the source only. It never approves the published binary.',
    },
    warning: {
      title: 'Warning',
      icon: 'warning',
      tone: 'danger',
      role: 'warner',
      note: 'If you trust this signer, Haps blocks installing and updating this release.',
    },
    withdrawn: { title: 'Withdrawn', icon: 'info', tone: 'neutral', role: 'voucher' },
  }
  const label = $derived(LABELS[kind])
  const time = $derived(Math.floor(claim.timeMs / 1000))
</script>

<article class={`claim ${label.tone}`}>
  <header>
    <span class="kind"><Icon name={label.icon} size={15} />{label.title}</span>
    <span class="date muted">{formatDate(time)}</span>
  </header>
  <Identity pubkey={claim.signer} size={32} />
  <Statements pubkey={claim.signer} role={label.role} showStats={false} />
  {#if claim.note}<blockquote>{claim.note}</blockquote>{/if}
  {#if claim.audit}
    <dl class="evidence">
      <div><dt>Method</dt><dd>{claim.audit.method}</dd></div>
      <div><dt>Provenance</dt><dd>{claim.audit.provenance}</dd></div>
      <div><dt>Binary match</dt><dd>{claim.audit.binary_match ? 'Published bytes matched the audited build' : 'Not claimed'}</dd></div>
      {#if claim.audit.reviewer}
        <div>
          <dt>Reviewer</dt>
          <dd>
            {claim.audit.reviewer.agent}{#if claim.audit.reviewer.reported_model} · reported model {claim.audit.reviewer.reported_model}{:else if claim.audit.reviewer.requested_model} · requested model {claim.audit.reviewer.requested_model}{/if}
          </dd>
        </div>
      {/if}
    </dl>
  {/if}
  {#if label.note}<p class="kind-note">{label.note}</p>{/if}
</article>

<style>
  .claim {
    --iris-surface-rgb: 22 23 26;
    border: 1px solid var(--line);
    border-radius: 12px;
    padding: 16px;
    background: var(--surface);
    display: grid;
    gap: 10px;
  }
  .claim.danger {
    border-color: var(--danger-line);
    background: var(--danger-bg);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
  }
  .kind {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    font-weight: 600;
    font-size: 14px;
  }
  .positive .kind {
    color: var(--positive);
  }
  .danger .kind {
    color: var(--danger-text);
  }
  .date {
    font-size: 12px;
  }
  blockquote {
    margin: 0;
    padding: 2px 0 2px 12px;
    border-left: 2px solid var(--line);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 14px;
  }
  .evidence {
    margin: 0;
    display: grid;
    gap: 4px;
    font-size: 13px;
  }
  .evidence div {
    display: grid;
    grid-template-columns: 110px 1fr;
    gap: 8px;
  }
  dt {
    color: var(--text-muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .kind-note {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }
  @media (max-width: 520px) {
    .evidence div {
      grid-template-columns: 1fr;
      gap: 0;
    }
  }
</style>
