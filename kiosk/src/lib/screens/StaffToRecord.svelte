<!-- Staff: unpaid bookings from hh.v_to_record, with optional tip entry. -->
<script lang="ts">
  import { formatPrice, isSignedOutError, staffApi, type ToRecordBooking } from '$lib/api';
  import { shortDateTime } from '$lib/dates';
  import { flow, resetFlow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';

  let items = $state<ToRecordBooking[] | null>(null);
  let error = $state('');
  let activeId = $state<string | null>(null);
  let tipDollars = $state('0');
  let saving = $state(false);

  async function load() {
    if (!flow.staffToken) return resetFlow();
    error = '';
    try {
      items = await staffApi.toRecord(flow.staffToken);
    } catch (e) {
      if (isSignedOutError(e)) resetFlow();
      else error = String(e);
    }
  }

  $effect(() => {
    load();
  });

  function startRecord(b: ToRecordBooking) {
    activeId = b.id;
    tipDollars = '0';
  }

  async function record(b: ToRecordBooking) {
    if (!flow.staffToken || saving) return;
    const tipNum = Number(tipDollars.trim() || '0');
    if (Number.isNaN(tipNum) || tipNum < 0) {
      error = 'Enter a valid tip amount (0 or more).';
      return;
    }
    const paidCents = b.priceCents ?? 0;
    const tipCents = Math.round(tipNum * 100);
    saving = true;
    error = '';
    try {
      await staffApi.markPaid(flow.staffToken, b.id, paidCents, tipCents);
      activeId = null;
      await load();
    } catch (e) {
      if (isSignedOutError(e)) resetFlow();
      else error = String(e);
    } finally {
      saving = false;
    }
  }
</script>

<TopBar label="To mark paid" />
<main>
  <h1 style="font-size:2.4rem">To mark paid</h1>
  <p class="muted" style="margin-top:0.3rem">Record payments taken on Lindsey's mobile device.</p>

  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#if items === null}
    <p class="muted" style="margin-top:1rem">Loading…</p>
  {:else if items.length === 0}
    <p class="muted" style="margin-top:1rem">All caught up — no unpaid visits waiting to be recorded.</p>
  {:else}
    <ul class="list">
      {#each items as b (b.id)}
        <li class="card">
          <div class="info">
            <strong>{b.clientName}</strong>
            <span>{shortDateTime(b.start)} · {b.serviceName} ({b.minutes} min)</span>
            <small class="muted">Amount: {formatPrice(b.priceCents)}</small>
          </div>

          {#if activeId === b.id}
            <div class="record-box">
              <label for="tip-{b.id}">Tip (\$)</label>
              <input id="tip-{b.id}" type="text" inputmode="decimal" autocomplete="off" bind:value={tipDollars} />
              <button onclick={() => (activeId = null)}>Cancel</button>
              <button class="primary" disabled={saving} onclick={() => record(b)}>
                {saving ? 'Saving…' : 'Confirm paid'}
              </button>
            </div>
          {:else}
            <button class="primary" onclick={() => startRecord(b)}>Mark paid</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</main>

<style>
  .list { list-style: none; padding: 0; margin: 1.2rem 0 0; display: flex; flex-direction: column; gap: 0.8rem; }
  .card {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
    flex-wrap: wrap;
    padding: 1rem 1.2rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 1rem;
  }
  .info { display: flex; flex-direction: column; gap: 0.2rem; }
  .record-box { display: flex; align-items: center; gap: 0.6rem; flex-wrap: wrap; }
  .record-box input { width: 6.5rem; }
  .error { margin-top: 1rem; color: var(--accent); }
</style>
