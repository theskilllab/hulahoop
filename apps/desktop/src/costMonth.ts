/**
 * The month's spend as Cost control shows it. The menu bar status reads the
 * same numbers, so both take them from here.
 */
import type { CostReport } from "./api";

/** A dollar amount the way Cost control writes it; sub-dollar amounts keep four places. */
export const money = (value: number | null) =>
  value === null ? "—" : `$${value.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: value < 1 ? 4 : 2 })}`;

/** One subscription plan's use this month. */
export interface PlanMonth {
  connectorId: string;
  label: string;
  usedTokens: number;
  allowanceTokens: number | null;
}

/** The month to date, whatever period or filter the report was loaded with. */
export interface MonthSpend {
  spent: number;
  budget: number | null;
  /** Month-end spend at this month's daily pace; null before a day has elapsed. */
  projected: number | null;
  plans: PlanMonth[];
}

/** The month's spend, budget, pace and plan use from a cost report. */
export function monthSpend(report: CostReport): MonthSpend {
  const spent = report.month.equivalentUsd;
  const projected = report.monthElapsedDays > 0 ? (spent * report.monthTotalDays) / report.monthElapsedDays : null;
  const plans = report.plans.map((plan) => {
    const usage = report.planUsage.find((row) => row.label === plan.connectorId);
    return {
      connectorId: plan.connectorId,
      label: plan.label,
      usedTokens: usage ? usage.tokensIn + usage.tokensOut : 0,
      allowanceTokens: plan.allowanceTokens,
    };
  });
  return { spent, budget: report.settings.apiBudgetUsd, projected, plans };
}
