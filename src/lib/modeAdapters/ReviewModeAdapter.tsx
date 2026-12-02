import { ReviewQueue } from "../../components/today/ReviewQueue";
import type { ModeAdapterProps } from "../modeRegistry";

export function ReviewModeAdapter({ scope, commands }: ModeAdapterProps) {
  return <ReviewQueue key={scope.workspacePath} workPath={scope.workspacePath} onOpen={commands.openReviewTarget} />;
}
