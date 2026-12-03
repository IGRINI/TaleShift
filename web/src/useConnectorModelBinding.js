import { useCallback, useMemo, useState } from "react";
import { architectEffortOptions, normalizeModelBinding, resolveModelBinding } from "./connectorCatalog.js";

// Shared state machine for the three architect surfaces. A restored server
// binding locks the connector; a fresh history starts from the application
// default and locks as soon as its first request is submitted. The model never
// locks and can be changed between turns.
export default function useConnectorModelBinding(initialBinding, connectors, models, fallbackEfforts) {
  const [selection, setSelection] = useState(null);
  const [connectorLocked, setConnectorLocked] = useState(false);
  const [bindingLoading, setBindingLoading] = useState(false);
  const [bindingLoadFailed, setBindingLoadFailed] = useState(false);

  const binding = useMemo(() => resolveModelBinding(
    selection || initialBinding, connectors, models
  ), [selection, initialBinding, connectors, models]);
  const effortOptions = useMemo(() => architectEffortOptions(
    binding, models, fallbackEfforts
  ), [binding, models, fallbackEfforts]);
  const effort = selection?.reasoning_effort;
  const modelBinding = useMemo(() => ({
    ...binding, reasoning_effort: effortOptions.includes(effort) ? effort : "default",
  }), [binding, effortOptions, effort]);

  const setModelBinding = useCallback((next) => {
    const levels = architectEffortOptions(next, models, fallbackEfforts);
    const requested = next.reasoning_effort ?? modelBinding.reasoning_effort;
    setSelection({ ...next, reasoning_effort: levels.includes(requested) ? requested : "default" });
  }, [models, fallbackEfforts, modelBinding]);

  const resetModelBinding = useCallback((persisted) => {
    const bound = Boolean(normalizeModelBinding(persisted).connector_id);
    setSelection(bound ? persisted : null);
    setConnectorLocked(bound);
    setBindingLoading(false);
    setBindingLoadFailed(false);
  }, []);

  const lockConnector = useCallback(() => setConnectorLocked(true), []);

  return {
    modelBinding,
    setModelBinding,
    effortOptions,
    connectorLocked,
    bindingLoading,
    setBindingLoading,
    bindingLoadFailed,
    setBindingLoadFailed,
    lockConnector,
    resetModelBinding,
  };
}
