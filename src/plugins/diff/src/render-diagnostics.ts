import { useRenderDiagnostic } from '../../../render-diagnostics';

export { renderDiagnostic as diffDiagnostic } from '../../../render-diagnostics';

/** The application owns the runtime diagnostic switch shared by all plugins. */
export function useDiffRenderDiagnostic(component: string, inputs: Record<string, unknown>) {
  useRenderDiagnostic(component, inputs);
}
