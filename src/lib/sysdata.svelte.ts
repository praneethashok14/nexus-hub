import { api, type Snapshot } from "./api";

const HISTORY = 60;

/** One shared poller for system stats. It only runs while a visible page needs it. */
class SysData {
  snap = $state<Snapshot | null>(null);
  cpuHist = $state<number[]>([]);
  memHist = $state<number[]>([]);
  rxHist = $state<number[]>([]);
  txHist = $state<number[]>([]);
  error = $state("");
  private users = 0;
  private timer: ReturnType<typeof setInterval> | null = null;

  private push(arr: number[], v: number) {
    arr.push(v);
    if (arr.length > HISTORY) arr.splice(0, arr.length - HISTORY);
  }

  private async tick() {
    try {
      const s = await api.sysSnapshot();
      this.snap = s;
      this.push(this.cpuHist, s.cpu);
      this.push(this.memHist, s.mem_total ? (s.mem_used / s.mem_total) * 100 : 0);
      this.push(this.rxHist, s.net_rx);
      this.push(this.txHist, s.net_tx);
      this.error = "";
    } catch (e) {
      this.error = String(e);
    }
  }

  /** Call from an $effect while the page is visible; returns the cleanup. */
  use(): () => void {
    this.users++;
    if (!this.timer) {
      this.tick();
      this.timer = setInterval(() => this.tick(), 1000);
    }
    return () => {
      this.users--;
      if (this.users <= 0 && this.timer) {
        clearInterval(this.timer);
        this.timer = null;
        this.users = 0;
      }
    };
  }
}

export const sys = new SysData();
