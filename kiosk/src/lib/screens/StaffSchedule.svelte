<!-- Staff: read-only view of hh.weekly_hours and hh.booking_rules. -->
<script lang="ts">
  import { isSignedOutError, staffApi, type ScheduleInfo } from '$lib/api';
  import { flow, resetFlow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';

  let info = $state<ScheduleInfo | null>(null);
  let error = $state('');

  $effect(() => {
    if (!flow.staffToken) return resetFlow();
    error = '';
    staffApi
      .schedule(flow.staffToken)
      .then((res) => (info = res))
      .catch((e) => {
        if (isSignedOutError(e)) resetFlow();
        else error = String(e);
      });
  });
</script>

<TopBar label="Schedule" />
<main>
  <h1 style="font-size:2.4rem">Schedule &amp; Booking Rules</h1>
  <p class="muted" style="margin-top:0.3rem">Read-only on the kiosk. Edit hours and rules on the website admin.</p>

  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#if info}
    <div class="layout">
      <section class="panel">
        <h2>Weekly hours</h2>
        {#if info.hours.length === 0}
          <p class="muted">No hours configured.</p>
        {:else}
          <dl>
            {#each info.hours as h (h.isoWeekday)}
              <dt>{h.dayName}</dt>
              <dd>
                {h.opensAt} – {h.closesAt}
                {#if h.lunchStart && h.lunchEnd}
                  <span class="muted"> (Lunch {h.lunchStart}–{h.lunchEnd})</span>
                {/if}
              </dd>
            {/each}
          </dl>
        {/if}
      </section>

      <section class="panel">
        <h2>Booking rules</h2>
        <dl>
          <dt>Start grid</dt><dd>Every {info.stepMinutes} min</dd>
          <dt>Buffer between clients</dt><dd>{info.bufferMinutes} min</dd>
          <dt>Minimum notice</dt><dd>{Math.round(info.minNoticeMinutes / 60)} hours ({info.minNoticeMinutes} min)</dd>
          <dt>Max advance</dt><dd>{info.maxAdvanceDays} days</dd>
        </dl>
      </section>
    </div>
  {:else if !error}
    <p class="muted" style="margin-top:1rem">Loading schedule…</p>
  {/if}
</main>

<style>
  .layout { display: grid; grid-template-columns: 1fr 1fr; gap: 1.5rem; margin-top: 1.2rem; }
  :global(html[data-text-size='large']) .layout { grid-template-columns: 1fr; }
  .panel { background: var(--surface); border: 1px solid var(--border); border-radius: 1.2rem; padding: 1.2rem 1.4rem; }
  h2 { margin-bottom: 0.8rem; }
  dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 0.6rem 1.4rem; }
  dt { color: var(--muted); }
  dd { margin: 0; font-weight: 700; }
  .error { margin-top: 1rem; color: var(--accent); }
</style>
