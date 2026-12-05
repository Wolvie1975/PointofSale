<!-- Staff: Today & Calendar bookings from hh.v_booking_staff. -->
<script lang="ts">
  import { formatPrice, isSignedOutError, staffApi, type StaffBooking } from '$lib/api';
  import { daysFromToday, longDate, shortDateTime } from '$lib/dates';
  import { flow, resetFlow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';

  type Range = 'today' | 'week' | 'month';
  let range = $state<Range>('today');
  let bookings = $state<StaffBooking[] | null>(null);
  let error = $state('');

  async function load() {
    if (!flow.staffToken) return resetFlow();
    error = '';
    const from = daysFromToday(0);
    const to = range === 'today' ? from : range === 'week' ? daysFromToday(6) : daysFromToday(29);
    try {
      bookings = await staffApi.bookings(flow.staffToken, from, to);
    } catch (e) {
      if (isSignedOutError(e)) resetFlow();
      else error = String(e);
    }
  }

  $effect(() => {
    void range;
    load();
  });

  function openClient(clientId: string) {
    flow.staffClientId = clientId;
    flow.screen = 'staffClient';
  }
</script>

<TopBar label="Today & Calendar" />
<main>
  <div class="head">
    <h1 style="font-size:2.4rem">Appointments</h1>
    <div class="tabs" role="group" aria-label="Date range">
      <button class="choice" class:on={range === 'today'} onclick={() => (range = 'today')}>Today</button>
      <button class="choice" class:on={range === 'week'} onclick={() => (range = 'week')}>Next 7 days</button>
      <button class="choice" class:on={range === 'month'} onclick={() => (range = 'month')}>Next 30 days</button>
    </div>
  </div>

  {#if range === 'today'}
    <p class="muted" style="margin-top:0.3rem">{longDate(daysFromToday(0))}</p>
  {/if}

  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#if bookings === null}
    <p class="muted" style="margin-top:1rem">Loading appointments…</p>
  {:else if bookings.length === 0}
    <p class="muted" style="margin-top:1rem">No appointments in this range.</p>
  {:else}
    <ul class="list">
      {#each bookings as b (b.id)}
        <li class="row">
          <div class="info">
            <strong>{shortDateTime(b.start)}</strong>
            <span>{b.clientName} · {b.serviceName} ({b.minutes} min)</span>
            <small class="muted">
              {b.status} · {b.source} · {formatPrice(b.priceCents)}
              {#if b.payment === 'paid'}
                · Paid{b.tipCents ? ` (+${formatPrice(b.tipCents)} tip)` : ''}
              {:else}
                · Unpaid
              {/if}
            </small>
          </div>
          <button onclick={() => openClient(b.clientId)}>Client ›</button>
        </li>
      {/each}
    </ul>
  {/if}
</main>

<style>
  .head { display: flex; justify-content: space-between; align-items: center; gap: 1rem; flex-wrap: wrap; }
  .tabs { display: flex; gap: 0.6rem; flex-wrap: wrap; }
  .tabs button { padding: 0.5rem 1rem; min-height: 3rem; }
  .list { list-style: none; padding: 0; margin: 1.2rem 0 0; display: flex; flex-direction: column; gap: 0.7rem; }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
    padding: 0.9rem 1.2rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 1rem;
  }
  .info { display: flex; flex-direction: column; gap: 0.2rem; }
  .error { margin-top: 1rem; color: var(--accent); }
</style>
