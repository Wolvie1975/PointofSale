<script lang="ts">
  import { onMount } from 'svelte';
  import QRCode from 'qrcode';
  import { formatPrice } from '$lib/api';
  import { flow, resetFlow } from '$lib/flow.svelte';
  import { longDate } from '$lib/dates';
  import TopBar from '$lib/components/TopBar.svelte';

  const c = flow.confirmation;
  let qrDataUrl = $state('');

  // Back to Home for the next client after 30 s
  onMount(() => {
    if (c?.appointmentUrl) {
      QRCode.toDataURL(c.appointmentUrl, { width: 220, margin: 1 }).then((url) => {
        qrDataUrl = url;
      }).catch(() => {});
    }
    const t = setTimeout(resetFlow, 30_000);
    return () => clearTimeout(t);
  });
</script>

<TopBar />
<main class="done">
  <h1>You're booked</h1>
  {#if c}
    <div class="summary">
      <dl>
        <dt>Treatment</dt><dd>{c.serviceName}, {c.minutes} min</dd>
        <dt>When</dt><dd>{longDate(c.date)} at {c.startLabel}</dd>
        <dt>Price</dt><dd>{formatPrice(c.priceCents)}</dd>
      </dl>
      {#if qrDataUrl}
        <div class="qr-box">
          <img src={qrDataUrl} alt="QR code for your appointment details and calendar link" width="180" height="180" />
          <p class="muted qr-caption">Scan to save to your calendar</p>
        </div>
      {/if}
    </div>
  {/if}
  <p class="muted">Payment is taken at your appointment.</p>
  <button class="primary" onclick={resetFlow}>Done</button>
</main>

<style>
  .done { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 1.2rem; text-align: center; }
  h1 { font-size: 2.8rem; }
  .summary { display: flex; align-items: center; gap: 1.6rem; flex-wrap: wrap; justify-content: center; margin: 0.5rem 0; }
  dl {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 0.6rem 1.5rem;
    padding: 1.2rem 1.6rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 1.2rem;
    text-align: left;
  }
  dt { color: var(--muted); }
  dd { margin: 0; font-weight: 700; }
  .qr-box {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.4rem;
    padding: 0.8rem;
    background: #fff;
    border-radius: 1rem;
  }
  .qr-caption { color: #333; font-size: 0.85rem; font-weight: 700; }
  button { margin-top: 0.5rem; min-width: 12rem; }
</style>
