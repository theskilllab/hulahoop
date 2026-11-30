import { useEffect, useMemo, useState } from "react";
import {
  loadCostReport, saveCostPlan, saveCostSettings,
  type Agent, type CostReport, type CostTotals,
} from "../api";
import PageHeader from "../PageHeader";
import Select from "../components/Select";
import Seg from "../components/Seg";
import { Scatter, StackedBars, useTip, type Dot, type Series } from "./CostCharts";

const number = (value: number) => value.toLocaleString("en-US", { maximumFractionDigits: 1 });
const money = (value: number | null) => value === null ? "—" : `$${value.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: value < 1 ? 4 : 2 })}`;
const average = (sum: number, count: number) => count ? sum / count : null;
const time = (minutes: number | null) => minutes === null ? "—" : minutes >= 60 ? `${number(minutes / 60)}h` : `${number(minutes)}m`;
const percent = (numerator: number, denominator: number) => denominator ? `${number(100 * numerator / denominator)}%` : "—";
const compact = (value: number) => value >= 1e6 ? `${number(value / 1e6)}M` : value >= 1e3 ? `${number(value / 1e3)}k` : number(value);
const periodName = { today: "Today", "3d": "Last 3 days", "7d": "Last 7 days", "30d": "Last 30 days", mtd: "Month to date" };
const modelColors = ["var(--accent)", "var(--brand)", "var(--ok)", "var(--warn)", "var(--text-2)", "var(--muted)"];

type Period = CostReport["period"];
type View = "chart" | "table";
type Measure = "cost" | "tokens";
const tokens = (row: { tokensIn: number; tokensOut: number }) => row.tokensIn + row.tokensOut;
const emptyTotals: CostTotals = { runs: 0, succeeded: 0, failed: 0, cancelled: 0, tokensIn: 0,
  tokensOut: 0, cacheRead: 0, cacheWrite: 0, knownCostRuns: 0, equivalentUsd: 0,
  knownCashRuns: 0, cashUsd: 0, activeRuns: 0, activeMinutes: 0, knownTurnRuns: 0,
  turns: 0, knownToolRuns: 0, tools: 0 };

function Delta({ current, previous, suffix = "" }: { current: number | null; previous: number | null; suffix?: string }) {
  if (current === null || previous === null || previous === 0) return <small className="dim">Prior period —</small>;
  const change = (current - previous) / Math.abs(previous) * 100;
  return <small className="dim">{change >= 0 ? "+" : ""}{number(change)}% vs prior{suffix}</small>;
}

function Tile({ label, value, detail, previous, current }: { label: string; value: string; detail: string; previous?: number | null; current?: number | null }) {
  return <article className="cost-tile">
    <span className="label">{label}</span>
    <strong>{value}</strong>
    <span className="dim">{detail}</span>
    {previous !== undefined && current !== undefined ? <Delta current={current} previous={previous} /> : null}
  </article>;
}

export default function Cost({ workspaceId, agents, onOpen }: {
  workspaceId: string; agents: Agent[]; onOpen: (id: string) => void;
}) {
  const [period, setPeriod] = useState<Period>("30d");
  const [agent, setAgent] = useState("");
  const [model, setModel] = useState("");
  const [measure, setMeasure] = useState<Measure>("cost");
  const [trendView, setTrendView] = useState<View>("chart");
  const [failureView, setFailureView] = useState<View>("chart");
  const [report, setReport] = useState<CostReport | null>(null);
  const [error, setError] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [editing, setEditing] = useState(false);
  const [budget, setBudget] = useState("");
  const [target, setTarget] = useState("");
  const [connector, setConnector] = useState("claude-sub");
  const tip = useTip();
  const [fee, setFee] = useState("");
  const [allowance, setAllowance] = useState("");

  useEffect(() => {
    let live = true;
    loadCostReport(workspaceId, period, agent || null, model || null)
      .then((data) => { if (live) { setReport(data); setError(""); } })
      .catch((reason: Error) => { if (live) setError(reason.message); });
    return () => { live = false; };
  }, [workspaceId, period, agent, model, refresh]);

  const save = async () => {
    const b = budget.trim() === "" ? null : Number(budget);
    const t = target.trim() === "" ? null : Number(target);
    if ((b !== null && (!Number.isFinite(b) || b < 0)) ||
      (t !== null && (!Number.isFinite(t) || t < 0 || t > 100))) {
      setError("Enter a nonnegative budget and a success target from 0 to 100."); return;
    }
    try {
      await saveCostSettings(workspaceId, b, t);
      setEditing(false); setRefresh((value) => value + 1);
    } catch (reason) { setError((reason as Error).message); }
  };
  const savePlan = async () => {
    const cost = Number(fee), value = allowance.trim() ? Number(allowance) : null;
    if (!fee.trim() || !Number.isFinite(cost) || cost < 0 ||
      (value !== null && (!Number.isInteger(value) || value < 0 || value > 2_147_483_647))) {
      setError("Enter a valid monthly fee and optional allowance."); return;
    }
    try {
      const label = { "claude-sub": "Claude Max", pi: "Pi plan", "opencode-go": "OpenCode Go", "claude-api": "Claude API" }[connector] ?? connector;
      await saveCostPlan(workspaceId, connector, label, cost, value);
      setFee(""); setAllowance(""); setRefresh((previous) => previous + 1);
    } catch (reason) { setError((reason as Error).message); }
  };

  const c = report?.current, p = report?.previous, task = report?.tasks, prior = report?.priorTasks;
  const byCost = measure === "cost";
  // Every cost here is what the run would cost at API rates, whoever paid for it.
  // A run without a price is left out of cost figures and counted in the note.
  const amount = (row: { equivalentUsd: number; tokensIn: number; tokensOut: number }) => byCost ? row.equivalentUsd : tokens(row);
  const show = (value: number | null) => value === null ? "—" : byCost ? money(value) : compact(value);
  const unit = byCost ? "Cost" : "Tokens";
  const perTask = (cohort: typeof task) => cohort ? average(amount(cohort), cohort.tasks) : null;
  const perRun = (row: typeof c) => row ? average(amount(row), byCost ? row.knownCostRuns : row.runs) : null;

  // Each filter offers only what goes with the other: an agent's models, a model's agents.
  const pairs = report?.pairs ?? [];
  const agentOptions = useMemo(() => [
    { value: "", label: "All agents" },
    ...agents.filter((item) => !model || item.id === agent || pairs.some((pair) => pair.agentId === item.id && pair.model === model))
      .map((item) => ({ value: item.id, label: item.name })),
  ], [agents, agent, model, pairs]);
  const modelOptions = useMemo(() => {
    // Only models that runs reported: an agent's setting may be a short alias no run is counted under.
    const names = pairs.filter((pair) => !agent || pair.agentId === agent).map((pair) => pair.model);
    return [{ value: "", label: "All models" },
      ...[...new Set([...names, model].filter(Boolean))].sort().map((name) => ({ value: name, label: name }))];
  }, [agent, model, pairs]);

  const dayModels = report?.dailyModels ?? [];
  const modelNames = [...new Set([...dayModels.map((entry) => entry.model), ...(report?.models ?? []).map((row) => row.label),
    ...(report?.modelTasks ?? []).map((row) => row.label)])].sort();
  const colorOf = (name: string) => modelColors[Math.max(0, modelNames.indexOf(name)) % modelColors.length];
  const days = report ? Array.from({ length: Math.ceil((Date.parse(report.end) - Date.parse(report.start)) / 86_400_000) }, (_, index) => {
    const label = new Date(Date.parse(report.start) + index * 86_400_000).toISOString().slice(0, 10);
    return report.daily.find((day) => day.label === label) ?? { ...emptyTotals, label };
  }) : [];
  const dayLabels = days.map((day) => day.label);
  const seriesOf = (value: (row: CostTotals) => number): Series[] => modelNames
    .map((name) => ({ name, color: colorOf(name), values: dayLabels.map((day) => {
      const row = dayModels.find((entry) => entry.day === day && entry.model === name);
      return row ? value(row) : 0;
    }) }))
    .filter((entry) => entry.values.some((v) => v > 0));
  const usageSeries = seriesOf(amount), failureSeries = seriesOf((row) => row.failed);
  const selectedPlans = report?.plans ?? [];
  const planFees = selectedPlans.reduce((sum, plan) => sum + plan.monthlyFeeUsd, 0);
  const unknownCosts = c ? c.runs - c.knownCostRuns : 0;
  const monthCost = report ? report.month.equivalentUsd : null;
  const budgetUsed = report?.settings.apiBudgetUsd && monthCost !== null ? monthCost / report.settings.apiBudgetUsd * 100 : null;
  const projected = monthCost !== null && report && report.monthElapsedDays > 0 ? monthCost * report.monthTotalDays / report.monthElapsedDays : null;
  const failedCost = report ? report.failureReasons.reduce((sum, row) => sum + row.equivalentUsd, 0) : null;
  const dots: Dot[] = (report?.modelTasks ?? []).filter((row) => row.tasks > 0 && row.runs > 0).map((row) => ({
    label: row.label, color: colorOf(row.label), x: amount(row) / row.tasks, y: row.succeededRuns / row.runs,
    rows: [
      { name: "Run success", value: percent(row.succeededRuns, row.runs) },
      { name: "Cost / task", value: money(row.equivalentUsd / row.tasks) },
      { name: "Tokens / task", value: compact(tokens(row) / row.tasks) },
      { name: "Agent time / task", value: time(row.activeMinutes / row.tasks) },
      { name: "Merged tasks", value: number(row.tasks) },
      { name: "Runs", value: number(row.runs) },
    ],
  }));
  const bestModel = (report?.models ?? []).filter((row) => row.knownCostRuns >= 3 && row.succeeded > 0)
    .sort((a, b) => a.equivalentUsd / a.succeeded - b.equivalentUsd / b.succeeded)[0];

  return <section className="screen cost-control">
    <PageHeader
      title="Cost control"
      subtitle={report ? `${report.start.slice(0, 10)} – ${report.end.slice(0, 10)} · UTC` : "Task efficiency · UTC periods"}
      actions={<>
        <Select label="Date range" value={period} searchable onChange={(value) => setPeriod(value as Period)}
          options={Object.entries(periodName).map(([value, label]) => ({ value, label }))} />
        <Select label="Agent" value={agent} searchable onChange={setAgent} options={agentOptions} />
        <Select label="Model" value={model} searchable onChange={setModel} options={modelOptions} />
        <Seg<Measure> label="Usage measure" value={measure} onChange={setMeasure}
          options={[{ value: "tokens", label: "Tokens" }, { value: "cost", label: "Cost" }]} />
      </>}
    />
    <div className="cost-body">
      {error ? <p role="alert" className="cost-error">{error}</p> : null}
      {!report ? <p className="dim">Loading cost report…</p> : <>
        <div className="cost-section-heading"><h2>Task efficiency</h2><span>Tasks merged in this period. Only runs by the chosen agent and model count, failed attempts included.</span></div>
        <div className="cost-kpis cost-kpis-three">
          <Tile label="Agent time / task" value={time(average(task!.activeMinutes, task!.tasks))} detail={`${number(task!.tasks)} merged tasks · ${number(task!.runs)} runs`} current={average(task!.activeMinutes, task!.tasks)} previous={average(prior!.activeMinutes, prior!.tasks)} />
          <Tile label="Agent time / run" value={time(average(c!.activeMinutes, c!.activeRuns))} detail={`${number(c!.runs)} finished runs`} current={average(c!.activeMinutes, c!.activeRuns)} previous={average(p!.activeMinutes, p!.activeRuns)} />
          <Tile label={`${unit} / task`} value={show(perTask(task))} detail={byCost ? `${number(task!.knownCostRuns)} / ${number(task!.runs)} runs priced` : `${compact(tokens(task!))} tokens on merged tasks`} current={perTask(task)} previous={perTask(prior)} />
          <Tile label={`${unit} / run`} value={show(perRun(c))} detail={byCost ? `${number(c!.knownCostRuns)} / ${number(c!.runs)} runs priced` : `${compact(tokens(c!))} tokens in the period`} current={perRun(c)} previous={perRun(p)} />
          <Tile label="Model turns / task" value={average(task!.turns, task!.tasks) === null ? "—" : number(task!.turns / task!.tasks)} detail={`${number(task!.knownTurnRuns)} / ${number(task!.runs)} runs measured`} current={average(task!.turns, task!.tasks)} previous={average(prior!.turns, prior!.tasks)} />
          <Tile label="Tool calls / task" value={average(task!.tools, task!.tasks) === null ? "—" : number(task!.tools / task!.tasks)} detail={`${number(task!.knownToolRuns)} / ${number(task!.runs)} runs measured`} current={average(task!.tools, task!.tasks)} previous={average(prior!.tools, prior!.tasks)} />
        </div>

        <div className="cost-section-heading"><h2>Spend & reliability</h2><span>Runs that finished in this period, at API rates.</span></div>
        <div className="cost-kpis cost-kpis-small">
          <Tile label="Cost / period" value={money(c!.equivalentUsd)} detail={`${number(c!.knownCostRuns)} / ${number(c!.runs)} runs priced`} current={c!.equivalentUsd} previous={p!.equivalentUsd} />
          <Tile label="Tokens" value={number(tokens(c!))} detail={`${number(c!.cacheRead)} cache read · ${number(c!.cacheWrite)} cache write`} current={tokens(c!)} previous={tokens(p!)} />
          <Tile label="Run success" value={percent(c!.succeeded, c!.runs)} detail={`${number(c!.succeeded)} successful / ${number(c!.runs)} finished`} current={average(c!.succeeded, c!.runs)} previous={average(p!.succeeded, p!.runs)} />
          <Tile label="Failed / timed out" value={number(c!.failed)} detail={`${money(failedCost)} wasted · ${report.unsuccessfulTasks} tasks with failed runs still open`} current={c!.failed} previous={p!.failed} />
        </div>
        <p className="cost-note">Every cost is what the run would cost at API rates, whether or not a subscription paid for it.{unknownCosts > 0 ? ` ${unknownCosts === 1 ? "1 finished run has" : `${number(unknownCosts)} finished runs have`} no price and ${unknownCosts === 1 ? "is" : "are"} left out of cost figures.` : ""}</p>

        <section className="cost-panel">
          <header className="cost-panel-head"><div><h2>{unit} per day, by model</h2><p>By the day a run finished. Hover or click a day for each model's value.</p></div>
            <div className="cost-actions"><div className="seg" aria-label="Usage display">
              {(["chart", "table"] as View[]).map((value) => <button key={value} aria-pressed={trendView === value} onClick={() => setTrendView(value)}>{value}</button>)}
            </div></div></header>
          {trendView === "chart" ? <>
            <StackedBars days={dayLabels} series={usageSeries} format={show} label={`Daily ${byCost ? "cost" : "tokens"} by model`} marks={tip.marks} />
            {!c?.runs ? <p className="dim">No finished runs in this period.</p> : null}
          </> : <div className="cost-scroll"><table className="table"><thead><tr><th>Day · model</th><th>Runs</th><th>Tokens</th><th>Cost</th><th>Failed</th></tr></thead>
            <tbody>{dayModels.map((entry) => <tr key={`${entry.day}-${entry.model}`}><td>{entry.day} · {entry.model}</td><td>{entry.runs}</td><td>{number(tokens(entry))}</td><td>{entry.knownCostRuns ? money(entry.equivalentUsd) : "—"}</td><td>{entry.failed}</td></tr>)}</tbody></table></div>}
          <div className="cost-legend">{usageSeries.map((entry) => <span key={entry.name}><i style={{ background: entry.color }} />{entry.name}</span>)}</div>
        </section>

        <div className="cost-two-columns">
          <section className="cost-panel"><h2>Agents · run activity</h2><div className="cost-scroll"><table className="table"><thead><tr><th>Agent</th><th>Runs</th><th>Success</th><th>Agent time / run</th><th>Cost</th></tr></thead>
            <tbody>{report.agents.map((row) => <tr key={row.label}><td>{row.label}</td><td>{row.runs}</td><td>{percent(row.succeeded, row.runs)}</td><td>{time(average(row.activeMinutes, row.activeRuns))}</td><td>{row.knownCostRuns ? money(row.equivalentUsd) : "—"}</td></tr>)}</tbody></table></div></section>
          <section className="cost-panel"><h2>Models · effort & efficiency</h2><div className="cost-scroll"><table className="table"><thead><tr><th>Model</th><th>Runs</th><th>Turns / run</th><th>Tools / run</th><th>Success</th><th>Cost / run</th></tr></thead>
            <tbody>{report.models.map((row) => <tr key={row.label}><td>{row.label}</td><td>{row.runs}</td><td>{row.knownTurnRuns === row.runs ? number(average(row.turns, row.runs) ?? 0) : "—"}</td><td>{row.knownToolRuns === row.runs ? number(average(row.tools, row.runs) ?? 0) : "—"}</td><td>{percent(row.succeeded, row.runs)}</td><td>{money(average(row.equivalentUsd, row.knownCostRuns))}</td></tr>)}</tbody></table></div></section>
        </div>

        <section className="cost-panel"><header className="cost-panel-head"><div><h2>Model trade-offs</h2><p>Run success against {byCost ? "cost" : "tokens"} per merged task, one dot per model. Hover or click a dot for its values.</p></div></header>
          <Scatter dots={dots} xLabel={`${unit} per merged task`} xFormat={show} target={report.settings.successTargetPercent} marks={tip.marks} />
          <p className="dim cost-verdict">{bestModel ? `Lowest cost per successful run (3 or more runs): ${bestModel.label} · ${money(bestModel.equivalentUsd / bestModel.succeeded)}. Compare like tasks before changing models.` : "A model needs at least 3 priced runs and one success to be compared."}</p>
          <div className="cost-scroll"><table className="table"><thead><tr><th>Model</th><th>Runs</th><th>Success</th><th>Cost / success</th></tr></thead><tbody>{report.models.map((row) => <tr key={row.label}><td>{row.label}</td><td>{row.runs}</td><td>{percent(row.succeeded, row.runs)}</td><td>{row.knownCostRuns && row.succeeded ? money(row.equivalentUsd / row.succeeded) : "—"}</td></tr>)}</tbody></table></div>
        </section>

        <section className="cost-panel"><header className="cost-panel-head"><div><h2>Failures</h2><p>Failed and timed-out runs per day, by model. Hover or click a day for each model's count.</p></div>
          <div className="seg" aria-label="Failure display">{(["chart", "table"] as View[]).map((value) => <button key={value} aria-pressed={failureView === value} onClick={() => setFailureView(value)}>{value}</button>)}</div></header>
          {failureView === "chart" ? <div className="cost-failure-bars">
            <StackedBars days={dayLabels} series={failureSeries} format={number} label="Failed or timed-out runs per day, by model" total="All models" marks={tip.marks} />
            <div className="cost-legend">{failureSeries.map((entry) => <span key={entry.name}><i style={{ background: entry.color }} />{entry.name}</span>)}</div>
          </div> : <div className="cost-scroll"><table className="table"><thead><tr><th>Day</th><th>Failed</th><th>All runs</th></tr></thead><tbody>{days.map((day) => <tr key={day.label}><td>{day.label}</td><td>{day.failed}</td><td>{day.runs}</td></tr>)}</tbody></table></div>}
          <div className="cost-reasons"><strong>Reasons</strong>{report.failureReasons.map((row) => <span key={row.label}>{row.label.replaceAll("_", " ")} · {row.failed}</span>)}</div>
          <h3>Recent failed / timed-out runs</h3><div className="cost-scroll"><table className="table"><thead><tr><th>Task</th><th>Agent · model</th><th>Reason</th><th>Finished</th><th>Cost</th></tr></thead><tbody>
            {report.failures.map((run) => <tr key={run.id}><td><button type="button" className="cost-task-link" onClick={() => onOpen(run.issueId)}>{run.issueKey} · {run.issueTitle}</button></td><td>{run.agent} · {run.model}</td><td>{run.reason.replaceAll("_", " ")}</td><td>{run.finishedAt.slice(0, 16).replace("T", " ")}</td><td>{money(run.apiEquivalentUsd)}</td></tr>)}
          </tbody></table>{!report.failures.length ? <p className="dim">No failed or timed-out runs in this period.</p> : null}</div>
        </section>

        <section className="cost-panel"><header className="cost-panel-head"><div><h2>Budget & plans</h2><p>Advisory monthly limit at API rates · USD</p></div><button className="ghost small" onClick={() => { setBudget(report.settings.apiBudgetUsd?.toString() ?? ""); setTarget(report.settings.successTargetPercent?.toString() ?? ""); setEditing(!editing); }}>Edit targets</button></header>
          {editing ? <div className="cost-edit"><label>Monthly budget <input type="number" min="0" step="0.01" value={budget} onChange={(event) => setBudget(event.target.value)} placeholder="Unset" /></label>
            <label>Run success target % <input type="number" min="0" max="100" step="1" value={target} onChange={(event) => setTarget(event.target.value)} placeholder="Unset" /></label>
            <button onClick={save}>Save targets</button></div> : null}
          <div className="cost-budget"><div><span className="label">Cost · month to date</span><strong>{money(monthCost)} / {money(report.settings.apiBudgetUsd)}</strong>
            <p className="dim">{report.month.knownCostRuns} / {report.month.runs} runs priced. All agents and models.</p>
            {budgetUsed !== null ? <div className="meter" role="meter" aria-label="Monthly budget used" aria-valuenow={Math.min(100, budgetUsed)} aria-valuemin={0} aria-valuemax={100}><span style={{ width: `${Math.min(100, budgetUsed)}%` }} /></div> : null}</div>
            <div><span className="label">Projected / month</span><strong>{money(projected)}</strong><p className="dim">At this month's daily pace. Plans cost {money(planFees)} a month, for reference.</p></div>
            <div><span className="label">Run success target</span><strong>{percent(c!.succeeded, c!.runs)} / {report.settings.successTargetPercent === null ? "—" : `${report.settings.successTargetPercent}%`}</strong><p className="dim">Target uses the current period's run success rate.</p></div></div>
          <div className="cost-plans">{selectedPlans.map((plan) => {
            const usage = report.planUsage.find((row) => row.label === plan.connectorId);
            const used = usage ? tokens(usage) : 0;
            return <span key={plan.connectorId}>{plan.label}: {money(plan.monthlyFeeUsd)}/mo · {number(used)} tokens used / {plan.allowanceTokens === null ? "—" : number(plan.allowanceTokens)} estimated allowance · {money(usage?.equivalentUsd ?? 0)} at API rates</span>;
          })}</div>
          <div className="cost-edit"><label>Plan <select value={connector} onChange={(event) => setConnector(event.target.value)}><option value="claude-sub">Claude Max</option><option value="opencode-go">OpenCode Go</option><option value="pi">Pi plan</option><option value="claude-api">Claude API</option></select></label>
            <label>Monthly fee <input type="number" min="0" step="0.01" value={fee} onChange={(event) => setFee(event.target.value)} placeholder="USD" /></label>
            <label>Est. tokens / month <input type="number" min="0" step="1" value={allowance} onChange={(event) => setAllowance(event.target.value)} placeholder="Optional" /></label>
            <button onClick={savePlan}>Save plan</button></div>
        </section>
      </>}
    </div>
    {tip.box}
  </section>;
}
