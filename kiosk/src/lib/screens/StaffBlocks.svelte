<!-- Staff: time blocks (hh.time_block) with overlap warning against hh.v_booking_staff. -->
<script lang="ts">
  import { isSignedOutError, staffApi, type StaffBooking, type TimeBlock } from '$lib/api';
  import { daysFromToday, shortDateTime } from '$lib/dates';
  import { flow, resetFlow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';

  let blocks = $state<TimeBlock[] | null>(null);
  let error = $state('');
  let date = $state(daysFromToday(0));
  let startTime = $state('12:00');
  let endTime = $state('13:00');
  let allDay = $state(false);
  let reason = $state('Personal');
  let note = $state('');
  let overlaps = $state<StaffBooking[] | null>(null);
  let saving = $state(false);
  let confirmDeleteId = $state<string | null>(null);

  async function load() {
    if (!flow.staffToken) return resetFlow();
    error = '';
    try {
      blocks = await staffApi.blocks(flow.staffToken, daysFromToday(0));
    } catch (e) {
      if (isSignedOutError(e)) resetFlow();
      else error = String(e);
    }
  }

  $effect(() => {
    load();
  });

  function rangeIso() {
    const s = allDay ? `${date}T00:00:00` : `${date}T${startTime}:00`;
    const e = allDay ? `${date}T23:59:59` : `${date}T${endTime}:00`;
    return [s, e];
  }

  async function checkAndSave(force = false) {
    if (!flow.staffToken || saving) return;
    error = '';
    const [startsAt, endsAt] = rangeIso();
    saving = true;
    try {
      if (!force) {
        const hits = await staffApi.blockOverlaps(flow.staffToken, startsAt, endsAt);
        if (hits.length > 0) {
          overlaps = hits;
          saving = false;
          return;
        }
      }
      await staffApi.addBlock(flow.staffToken, startsAt, endsAt, allDay, reason, note);
      overlaps = null;
      note = '';
      await load();
    } catch (e) {
      if (isSignedOutError(e)) resetFlow();
      else error = String(e);
    } finally {
      saving = false;
    }
  }

  async function remove(id: string) {
    if (!flow.staffToken) return resetFlow();
    try {
      await staffApi.deleteBlock(flow.staffToken, id);
      confirmDeleteId = null;
      await load();
    } catch (e) {
      if (isSignedOutError(e)) resetFlow();
      else error = String(e);
    }
  }
</script>

<TopBar label="Time blocks" />
<main>
  <h1 style="font-size:2.4rem">Time blocks</h1>

  <div class="layout">
    <section class="panel" aria-labelledby="add-block-h">
      <h2 id="add-block-h">Add block</h2>
      <div class="form">
        <label for="blk-date">Date</label>
        <input id="blk-date" type="date" bind:value={date} />

        <label for="blk-allday">All day</label>
        <input id="blk-allday" type="checkbox" bind:checked={allDay} style="width:auto;justify-self:start" />

        {#if !allDay}
          <label for="blk-start">Start</label>
          <input id="blk-start" type="time" bind:value={startTime} />

          <label for="blk-end">End</label>
          <input id="blk-end" type="time" bind:value={endTime} />
        {/if}

        <label for="blk-reason">Reason</label>
        <input id="blk-reason" type="text" autocomplete="off" bind:value={reason} />

        <label for="blk-note">Note</label>
        <input id="blk-note" type="text" autocomplete="off" placeholder="Optional" bind:value={note} />
      </div>

      {#if overlaps}
        <div class="warn" role="alert">
          <p><strong>Warning:</strong> This overlaps {overlaps.length} existing booking(s):</p>
          <ul>
            {#each overlaps as o (o.id)}
              <li>{shortDateTime(o.start)} — {o.clientName} ({o.serviceName})</li>
            {/each}
          </ul>
          <div class="row">
            <button onclick={() => (overlaps = null)}>Cancel</button>
            <button class="primary" disabled={saving} onclick={() => checkAndSave(true)}>Save block anyway</button>
          </div>
        </div>
      {:else}
        <div class="row" style="margin-top:1rem">
          <button class="primary" disabled={saving} onclick={() => checkAndSave(false)}>
            {saving ? 'Saving…' : 'Add block'}
          </button>
        </div>
      {/if}

      {#if error}<p class="error" role="alert">{error}</p>{/if}
    </section>

    <section aria-labelledby="upcoming-blocks-h">
      <h2 id="upcoming-blocks-h">Upcoming blocks</h2>
      {#if blocks === null}
        <p class="muted">Loading…</p>
      {:else if blocks.length === 0}
        <p class="muted">No upcoming blocks.</p>
      {:else}
        <ul class="list">
          {#each blocks as blk (blk.id)}
            <li class="blk">
              <div>
                <strong>{blk.reason || 'Block'}</strong>
                <div class="muted">
                  {shortDateTime(blk.startsAt)} – {shortDateTime(blk.endsAt)}
                  {#if blk.allDay}(All day){/if}
                </div>
                {#if blk.note}<small>{blk.note}</small>{/if}
              </div>
              {#if confirmDeleteId === blk.id}
                <div class="row">
                  <button onclick={() => (confirmDeleteId = null)}>Cancel</button>
                  <button class="primary" onclick={() => remove(blk.id)}>Delete</button>
                </div>
              {:else}
                <button onclick={() => (confirmDeleteId = blk.id)}>Remove</button>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  </div>
</main>

<style>
  .layout { display: grid; grid-template-columns: 1fr 1fr; gap: 1.5rem; margin-top: 1.2rem; align-items: start; }
  :global(html[data-text-size='large']) .layout { grid-template-columns: 1fr; }
  .panel { background: var(--surface); border: 1px solid var(--border); border-radius: 1.2rem; padding: 1.2rem; }
  .form { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 0.7rem 1rem; align-items: center; margin-top: 0.8rem; }
  label { font-weight: 700; }
  .row { display: flex; gap: 0.6rem; flex-wrap: wrap; }
  .warn { margin-top: 1rem; padding: 0.9rem; border: 2px solid var(--accent); border-radius: 0.9rem; display: flex; flex-direction: column; gap: 0.6rem; }
  .warn ul { margin: 0; padding-left: 1.2rem; }
  .list { list-style: none; padding: 0; margin: 0.8rem 0 0; display: flex; flex-direction: column; gap: 0.7rem; }
  .blk {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
    padding: 0.9rem 1.1rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 1rem;
  }
  .error { margin-top: 0.8rem; color: var(--accent); }
</style>
