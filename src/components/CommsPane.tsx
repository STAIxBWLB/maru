import { RefreshCcw, Settings } from "lucide-react";
import { memo, useMemo, useState } from "react";
import type { LegacyLaunchdService } from "../lib/api";
import type { ApprovalInput } from "../approval/ApprovalDialog";
import { useTranslation } from "../lib/i18n";
import { enumerateSourceChannels, sourceRunByChannel } from "../lib/inboxSources";
import type { KakaoRelayStatus } from "../lib/kakaoRelay";
import { latestActivityLine, type MissionProgress } from "../lib/missionProgress";
import type { ThemeMode } from "../lib/settings";
import type {
  InboxProcessedItem,
  InboxProcessedItemDetail,
  InboxProcessedStatus,
  InboxRuntimeConfig,
  InboxSourceRun,
  MissionRecord,
  ProviderAuthStatus,
  TelegramPollingStatus,
} from "../lib/types";
import { ProcessedItemsBrowser } from "./inbox/ProcessedItemsBrowser";
import {
  ProcessingMissionsPanel,
  inboxProcessChannel,
} from "./inbox/ProcessingMissionsPanel";
import { AllSourcesOverview } from "./comms/AllSourcesOverview";
import { KakaoRelayPanel } from "./comms/KakaoRelayPanel";
import { MigrationBanner } from "./comms/MigrationBanner";
import { SourceHeaderCard } from "./comms/SourceHeaderCard";
import { SourceSelector } from "./comms/SourceSelector";
import "./inbox/intake.css";
import { SourceControls } from "./comms/SourceControls";

interface CommsPaneProps {
  runtimeConfig: InboxRuntimeConfig;
  sourceRuns: InboxSourceRun[];
  /** Stable per-channel processed totals (unfiltered, uncapped). */
  processedCounts: Record<string, number>;
  processedItems: InboxProcessedItem[];
  processedLoading: boolean;
  processedRefreshing: boolean;
  processedError: string | null;
  processedStatusFilter: InboxProcessedStatus | "all";
  processedQuery: string;
  processedDetail: InboxProcessedItemDetail | null;
  processingMissions: MissionRecord[];
  processingLogLines: Record<string, string[]>;
  sourceFilter: string | null;
  actionBusy?: boolean;
  telegramPollingStatus: TelegramPollingStatus;
  authStatuses: Record<string, ProviderAuthStatus | null>;
  kakaoRelayStatus: KakaoRelayStatus | null;
  kakaoRelayUiUrl: string;
  themeMode: ThemeMode;
  workPath: string | null;
  onConfirmApproval: (input: ApprovalInput) => Promise<string | null>;
  refreshing: boolean;
  migrationServices: LegacyLaunchdService[];
  migrationBusy: boolean;
  onSourceFilter: (channel: string | null) => void;
  onProcessNow: (channel: string) => void;
  onRefresh: () => void;
  onProcessedStatusFilter: (status: InboxProcessedStatus | "all") => void;
  onProcessedQuery: (query: string) => void;
  onRefreshProcessed: () => void;
  onSelectProcessedItem: (item: InboxProcessedItem) => void | Promise<void>;
  onStopProcessingMission: (id: string) => void | Promise<void>;
  onRevealPath: (path: string) => void;
  onGwsReauth: () => void;
  onMsoReauth: () => void;
  msoReauthDisabled?: boolean;
  msoProcessDisabled?: boolean;
  onStartTelegramPolling: () => void;
  onStopTelegramPolling: () => void;
  onTelegramLogin: () => void;
  onDeepProcess: (channel: string) => void;
  onOpenCommsSettings: () => void;
  onRefreshMigration: () => void;
  onUnloadMigration: (plistPaths: string[]) => void;
}

export const CommsPane = memo(function CommsPane({
  runtimeConfig,
  sourceRuns,
  processedCounts,
  processedItems,
  processedLoading,
  processedRefreshing,
  processedError,
  processedStatusFilter,
  processedQuery,
  processedDetail,
  processingMissions,
  processingLogLines,
  sourceFilter,
  actionBusy = false,
  telegramPollingStatus,
  authStatuses,
  kakaoRelayStatus,
  kakaoRelayUiUrl,
  themeMode,
  workPath,
  onConfirmApproval,
  refreshing,
  migrationServices,
  migrationBusy,
  onSourceFilter,
  onProcessNow,
  onRefresh,
  onProcessedStatusFilter,
  onProcessedQuery,
  onRefreshProcessed,
  onSelectProcessedItem,
  onStopProcessingMission,
  onRevealPath,
  onGwsReauth,
  onMsoReauth,
  msoReauthDisabled = false,
  msoProcessDisabled = false,
  onStartTelegramPolling,
  onStopTelegramPolling,
  onTelegramLogin,
  onDeepProcess,
  onOpenCommsSettings,
  onRefreshMigration,
  onUnloadMigration,
}: CommsPaneProps) {
  const { t } = useTranslation();
  const [dismissedMissions, setDismissedMissions] = useState<Set<string>>(
    () => new Set(),
  );
  const channels = useMemo(() => enumerateSourceChannels(runtimeConfig), [runtimeConfig]);
  const runByChannel = useMemo(() => sourceRunByChannel(sourceRuns), [sourceRuns]);
  // Stable, unfiltered per-channel totals from the backend — independent of the
  // processed-items search/status filter and its result cap.
  const processedByChannel = useMemo(
    () => new Map(Object.entries(processedCounts)),
    [processedCounts],
  );
  const totalProcessed = useMemo(
    () => Object.values(processedCounts).reduce((sum, count) => sum + count, 0),
    [processedCounts],
  );
  const runningChannels = useMemo(() => {
    const set = new Set<string>();
    for (const mission of processingMissions) {
      const channel = inboxProcessChannel(mission);
      if (
        channel &&
        (mission.status === "running" || mission.status === "idle")
      ) {
        set.add(channel);
      }
    }
    return set;
  }, [processingMissions]);
  const progressByChannel = useMemo(() => {
    const map = new Map<string, MissionProgress>();
    for (const mission of processingMissions) {
      const channel = inboxProcessChannel(mission);
      if (!channel) continue;
      const current = map.get(channel);
      const active = mission.status === "running" || mission.status === "idle";
      if (current && !active) continue;
      map.set(channel, {
        missionId: mission.id,
        status: mission.status,
        startedAt: mission.startedAt,
        latestActivity: latestActivityLine(processingLogLines[mission.id]),
      });
    }
    return map;
  }, [processingMissions, processingLogLines]);
  const missionsForActive = useMemo(
    () =>
      sourceFilter
        ? processingMissions.filter(
            (mission) =>
              inboxProcessChannel(mission) === sourceFilter &&
              !dismissedMissions.has(mission.id),
          )
        : [],
    [dismissedMissions, processingMissions, sourceFilter],
  );

  return (
    <main className="comms-pane" tabIndex={-1}>
      <header className="comms-header">
        <div>
          <h2>{t("comms.title")}</h2>
          <p>{t("comms.dashboardSubtitle")}</p>
        </div>
        <div className="comms-header-actions">
          <button
            type="button"
            className="icon-button"
            onClick={onRefresh}
            disabled={refreshing}
            title={t("comms.refresh")}
            aria-label={t("comms.refresh")}
          >
            <RefreshCcw size={14} className={refreshing ? "spin" : undefined} />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={onOpenCommsSettings}
            title={t("comms.openSettings")}
            aria-label={t("comms.openSettings")}
          >
            <Settings size={14} />
          </button>
        </div>
      </header>
      <MigrationBanner
        services={migrationServices}
        busy={migrationBusy}
        onRefresh={onRefreshMigration}
        onUnload={onUnloadMigration}
      />
      <SourceSelector
        channels={channels}
        active={sourceFilter}
        counts={processedByChannel}
        total={totalProcessed}
        onChange={onSourceFilter}
      />
      <section className="comms-body">
        {sourceFilter === null ? (
          <AllSourcesOverview
            channels={channels}
            runByChannel={runByChannel}
            processedByChannel={processedByChannel}
            runningChannels={runningChannels}
            progressByChannel={progressByChannel}
            actionBusy={actionBusy}
            msoProcessDisabled={msoProcessDisabled}
            onProcessNow={onProcessNow}
            onSelect={onSourceFilter}
          />
        ) : (
          <div className="comms-source-detail">
            <SourceHeaderCard
              channel={sourceFilter}
              run={runByChannel.get(sourceFilter) ?? null}
              running={runningChannels.has(sourceFilter)}
              progress={progressByChannel.get(sourceFilter) ?? null}
              processedCount={processedByChannel.get(sourceFilter) ?? 0}
              actionBusy={actionBusy}
              processDisabled={sourceFilter === "mso" && msoProcessDisabled}
              onProcessNow={onProcessNow}
            />
            <SourceControls
              channel={sourceFilter}
              authStatus={authStatuses[sourceFilter] ?? null}
              pollingStatus={sourceFilter === "telegram" ? telegramPollingStatus : null}
              actionBusy={actionBusy}
              refreshing={refreshing}
              onRefresh={onRefresh}
              onReauth={
                sourceFilter === "gws"
                  ? onGwsReauth
                  : sourceFilter === "mso"
                    ? onMsoReauth
                    : sourceFilter === "telegram"
                      ? onTelegramLogin
                      : undefined
              }
              msoReauthDisabled={msoReauthDisabled}
              onDeepProcess={sourceFilter === "telegram" ? onDeepProcess : undefined}
              onStartPolling={onStartTelegramPolling}
              onStopPolling={onStopTelegramPolling}
              onOpenSettings={onOpenCommsSettings}
            />
            {sourceFilter === "kakao" ? (
              <KakaoRelayPanel
                status={kakaoRelayStatus}
                workPath={workPath}
                relayUiUrl={kakaoRelayUiUrl}
                themeMode={themeMode}
                onConfirmApproval={onConfirmApproval}
              />
            ) : null}
            <ProcessingMissionsPanel
              missions={missionsForActive}
              logLines={processingLogLines}
              onStop={onStopProcessingMission}
              onDismiss={(id) =>
                setDismissedMissions((current) => new Set(current).add(id))
              }
              emptyLabel={t("comms.source.noActiveProcess")}
              waitingLabel={t("comms.progress.waiting")}
            />
            <div className="comms-results">
              <h3 className="comms-results-title">{t("comms.results.title")}</h3>
              <ProcessedItemsBrowser
                items={processedItems}
                loading={processedLoading}
                refreshing={processedRefreshing}
                error={processedError}
                statusFilter={processedStatusFilter}
                query={processedQuery}
                detail={processedDetail}
                emptyTitle={t("comms.results.empty.title")}
                emptyDescription={t("comms.results.empty.description")}
                onStatusFilter={onProcessedStatusFilter}
                onQuery={onProcessedQuery}
                onRefresh={onRefreshProcessed}
                onSelect={onSelectProcessedItem}
                onRevealPath={onRevealPath}
              />
            </div>
          </div>
        )}
      </section>
    </main>
  );
});
