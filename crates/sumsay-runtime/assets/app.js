(() => {
  "use strict";

  const MCP_PROTOCOL_VERSION = "2026-07-28";
  const EVALUATE_TOOL = "calculator.evaluate";
  const REFERENCE_TOOL = "calculator.reference";
  const CLIENT_INFO = { name: "sumsay-local-ui", version: "0.15.0" };

  const form = document.getElementById("calculator-form");
  const expression = document.getElementById("expression");
  const evaluateButton = document.getElementById("evaluate");
  const clearButton = document.getElementById("clear");
  const operationStatus = document.getElementById("operation-status");
  const guide = document.getElementById("guide");
  const guideStatus = document.getElementById("guide-status");
  const guideContent = document.getElementById("guide-content");
  const resultCard = document.getElementById("result-card");
  const resultEyebrow = document.getElementById("result-eyebrow");
  const resultHeading = document.getElementById("result-heading");
  const resultState = document.getElementById("result-state");
  const displayValue = document.getElementById("display-value");
  const canonicalValue = document.getElementById("canonical-value");
  const typedValue = document.getElementById("typed-value");
  const bindingsValue = document.getElementById("bindings-value");
  const profileValue = document.getElementById("profile-value");
  const engineVersion = document.getElementById("engine-version");
  const catalogVersion = document.getElementById("catalog-version");
  const placeAliasCatalogVersion = document.getElementById("place-alias-catalog-version");
  const interpretationSection = document.getElementById("interpretation-section");
  const interpretationList = document.getElementById("interpretation-list");
  const diagnosticsSection = document.getElementById("diagnostics-section");
  const diagnosticsList = document.getElementById("diagnostics-list");
  const errorCard = document.getElementById("error-card");
  const errorMessage = document.getElementById("error-message");
  const errorDetailsWrap = document.getElementById("error-details-wrap");
  const errorDetails = document.getElementById("error-details");
  const requestJson = document.getElementById("request-json");
  const responseJson = document.getElementById("response-json");

  let activeRequest = null;
  let browserSessionReady = false;
  let nextRequestId = 1;
  let reference = null;
  let referenceRequest = null;

  class McpFailure extends Error {
    constructor(message, payload) {
      super(message);
      this.name = "McpFailure";
      this.payload = payload;
    }
  }

  function isRecord(value) {
    return value !== null && typeof value === "object" && !Array.isArray(value);
  }

  function field(record, ...names) {
    if (!isRecord(record)) {
      return undefined;
    }
    for (const name of names) {
      if (Object.prototype.hasOwnProperty.call(record, name)) {
        return record[name];
      }
    }
    return undefined;
  }

  function optionalText(value) {
    return typeof value === "string" && value.trim() ? value : null;
  }

  function asText(value, fallback = "—") {
    return optionalText(value) || fallback;
  }

  function humanize(value) {
    return String(value || "")
      .replace(/[_-]+/g, " ")
      .replace(/\b\w/g, (letter) => letter.toUpperCase());
  }

  function setText(element, value) {
    element.textContent = asText(value);
  }

  function setJson(element, value) {
    element.textContent = JSON.stringify(value, null, 2);
  }

  function setStatus(message) {
    operationStatus.textContent = message || "";
  }

  function setBusy(busy) {
    evaluateButton.disabled = busy;
    expression.setAttribute("aria-busy", busy ? "true" : "false");
  }

  function hideError() {
    errorCard.hidden = true;
    errorMessage.textContent = "";
    errorDetails.textContent = "";
    errorDetailsWrap.hidden = true;
  }

  function showError(message, details) {
    resultCard.hidden = true;
    errorCard.hidden = false;
    errorMessage.textContent = message;
    if (details === undefined) {
      errorDetails.textContent = "";
      errorDetailsWrap.hidden = true;
      return;
    }
    setJson(errorDetails, details);
    errorDetailsWrap.hidden = false;
  }

  function requestEnvelope(name, argumentsValue) {
    return {
      jsonrpc: "2.0",
      id: nextRequestId++,
      method: "tools/call",
      params: {
        name,
        arguments: argumentsValue,
        _meta: {
          "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL_VERSION,
          "io.modelcontextprotocol/clientInfo": CLIENT_INFO,
          "io.modelcontextprotocol/clientCapabilities": {}
        }
      }
    };
  }

  function requestPreview(envelope) {
    return {
      url: "/mcp",
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "MCP-Protocol-Version": MCP_PROTOCOL_VERSION,
        "Mcp-Method": "tools/call",
        "Mcp-Name": envelope.params.name
      },
      body: envelope
    };
  }

  function protocolMessage(payload, fallback) {
    const protocolError = field(payload, "error");
    if (isRecord(protocolError) && optionalText(protocolError.message)) {
      return protocolError.message;
    }
    const structured = field(field(payload, "result"), "structuredContent", "structured_content");
    const toolError = field(structured, "error");
    if (isRecord(toolError) && optionalText(toolError.message)) {
      return toolError.message;
    }
    return fallback;
  }

  async function callTool(name, argumentsValue, recordRaw = false, signal) {
    if (!browserSessionReady) {
      throw new McpFailure("The secure browser session is not ready. Reload this page to try again.");
    }

    const envelope = requestEnvelope(name, argumentsValue);
    if (recordRaw) {
      setJson(requestJson, requestPreview(envelope));
      responseJson.textContent = "Waiting for the local runtime…";
    }

    const response = await fetch("/mcp", {
      method: "POST",
      credentials: "same-origin",
      signal,
      headers: {
        "Content-Type": "application/json",
        "MCP-Protocol-Version": MCP_PROTOCOL_VERSION,
        "Mcp-Method": "tools/call",
        "Mcp-Name": name
      },
      body: JSON.stringify(envelope)
    });

    const responseText = await response.text();
    let payload;
    try {
      payload = responseText ? JSON.parse(responseText) : null;
    } catch (_) {
      payload = { raw_text: responseText };
    }
    if (recordRaw) {
      setJson(responseJson, payload);
    }

    if (!response.ok) {
      throw new McpFailure(
        protocolMessage(payload, `The local runtime returned HTTP ${response.status}.`),
        payload
      );
    }
    const result = field(payload, "result");
    if (!isRecord(result)) {
      throw new McpFailure("The local runtime returned an invalid MCP response.", payload);
    }
    if (result.isError === true) {
      throw new McpFailure(protocolMessage(payload, "The calculator request failed."), payload);
    }
    const structured = field(result, "structuredContent", "structured_content");
    if (!isRecord(structured)) {
      throw new McpFailure("The calculator response did not contain structured content.", payload);
    }
    return structured;
  }

  function interpretationSource(interpretation) {
    return optionalText(field(
      interpretation,
      "normalized_source",
      "normalizedSource",
      "canonical_source",
      "canonicalSource"
    ));
  }

  function interpretationTitle(template) {
    const titles = {
      operator_vocabulary: "English calculator operators",
      expression_question: "Calculator question",
      conversion_question: "Conversion question",
      time_question: "Time question",
      date_question: "Date question",
      semantic_arithmetic: "Natural arithmetic",
      semantic_function: "Natural function",
      semantic_percentage: "Natural percentage",
      semantic_programmer: "Natural programmer calculation",
      semantic_display: "Natural display format",
      semantic_temporal: "Natural date or time"
    };
    return titles[template] || "Calculator input";
  }

  function collectInterpretations(structured) {
    const interpretations = [];
    const seen = new Set();
    const add = (candidate) => {
      if (!isRecord(candidate)) {
        return;
      }
      const source = interpretationSource(candidate) || "";
      const template = optionalText(field(candidate, "template")) || "";
      const key = `${template}\u0000${source}`;
      if (!seen.has(key)) {
        seen.add(key);
        interpretations.push(candidate);
      }
    };
    const multiple = field(structured, "input_interpretations", "inputInterpretations");
    if (Array.isArray(multiple)) {
      multiple.forEach(add);
    }
    if (interpretations.length === 0) {
      add(field(structured, "input_interpretation", "inputInterpretation"));
    }
    return interpretations;
  }

  function describeCorrection(correction) {
    if (typeof correction === "string") {
      return correction;
    }
    if (!isRecord(correction)) {
      return null;
    }
    const from = optionalText(field(correction, "from", "original", "input"));
    const to = optionalText(field(correction, "to", "replacement", "output"));
    if (from && to) {
      return `${from} → ${to}`;
    }
    return optionalText(field(correction, "description", "reason", "message"));
  }

  function addInterpretationDetail(list, label, value) {
    const text = optionalText(value);
    if (!text) {
      return;
    }
    const item = document.createElement("li");
    item.textContent = `${label}: ${text}`;
    list.append(item);
  }

  function ignoredTexts(value) {
    const values = Array.isArray(value) ? value : value === undefined || value === null ? [] : [value];
    return values.map((entry) => optionalText(entry) || optionalText(field(entry, "text"))).filter(Boolean);
  }

  function useSuggestion(source, reason) {
    expression.value = source;
    expression.focus();
    setStatus(reason ? `Suggestion loaded: ${reason}. Press Evaluate to use it.` : "Suggestion loaded. Press Evaluate to use it.");
  }

  function suggestionSource(suggestion) {
    if (typeof suggestion === "string") {
      return suggestion;
    }
    return optionalText(field(
      suggestion,
      "canonical_source",
      "canonicalSource",
      "source",
      "normalized_source",
      "normalizedSource"
    ));
  }

  function renderSuggestionButtons(parent, suggestions) {
    if (!Array.isArray(suggestions)) {
      return;
    }
    const usable = suggestions.map((suggestion) => ({
      source: suggestionSource(suggestion),
      reason: optionalText(field(suggestion, "reason", "message", "description"))
    })).filter((suggestion) => suggestion.source);
    if (usable.length === 0) {
      return;
    }

    const container = document.createElement("div");
    const heading = document.createElement("p");
    const list = document.createElement("div");
    container.className = "suggestion-actions";
    heading.className = "suggestion-heading";
    heading.textContent = "Try an unambiguous expression";
    list.className = "suggestion-list";

    usable.forEach(({ source, reason }) => {
      const item = document.createElement("div");
      const button = document.createElement("button");
      const code = document.createElement("code");
      button.type = "button";
      button.className = "suggestion-button";
      button.setAttribute("aria-label", `Use suggestion: ${source}`);
      button.append("Use ");
      code.textContent = source;
      button.append(code);
      button.addEventListener("click", () => useSuggestion(source, reason));
      item.append(button);
      if (reason) {
        const note = document.createElement("p");
        note.className = "suggestion-reason";
        note.textContent = reason;
        item.append(note);
      }
      list.append(item);
    });
    container.append(heading, list);
    parent.append(container);
  }

  function renderInterpretations(structured) {
    interpretationList.replaceChildren();
    const interpretations = collectInterpretations(structured);
    if (interpretations.length === 0) {
      interpretationSection.hidden = true;
      return;
    }

    interpretations.forEach((interpretation, index) => {
      const card = document.createElement("article");
      const heading = document.createElement("div");
      const title = document.createElement("p");
      const source = document.createElement("code");
      const details = document.createElement("ul");
      const template = optionalText(field(interpretation, "template"));
      const confidence = optionalText(field(interpretation, "confidence"));
      const statementIndex = field(interpretation, "statement_index", "statementIndex");
      const statementLabel = Number.isInteger(statementIndex) ? `Statement ${statementIndex + 1}: ` : interpretations.length > 1 ? `Statement ${index + 1}: ` : "";

      card.className = "interpretation-card";
      heading.className = "interpretation-card-heading";
      title.className = "interpretation-label";
      title.textContent = `${statementLabel}${interpretationTitle(template)}`;
      source.className = "interpretation-source";
      source.textContent = interpretationSource(interpretation) || "No normalized source was supplied.";
      details.className = "interpretation-details";
      heading.append(title);

      if (confidence === "best_effort") {
        const badge = document.createElement("span");
        badge.className = "interpretation-confidence";
        badge.textContent = "Best effort";
        heading.append(badge);
      }
      const rules = field(interpretation, "rules");
      if (Array.isArray(rules) && rules.length > 0) {
        addInterpretationDetail(details, "Rules", rules.map(humanize).join(" · "));
      }
      if (Array.isArray(field(interpretation, "corrections"))) {
        field(interpretation, "corrections").map(describeCorrection).filter(Boolean).forEach((correction) => {
          addInterpretationDetail(details, "Correction", correction);
        });
      }
      ignoredTexts(field(interpretation, "ignored_preamble", "ignoredPreamble")).forEach((text) => addInterpretationDetail(details, "Ignored", text));
      ignoredTexts(field(interpretation, "ignored_fragments", "ignoredFragments")).forEach((text) => addInterpretationDetail(details, "Ignored", text));
      ignoredTexts(field(interpretation, "ignored_suffix", "ignoredSuffix")).forEach((text) => addInterpretationDetail(details, "Ignored", text));

      card.append(heading, source);
      if (details.childElementCount > 0) {
        card.append(details);
      }
      renderSuggestionButtons(card, field(interpretation, "suggestions"));
      interpretationList.append(card);
    });
    interpretationSection.hidden = false;
  }

  function renderDiagnostics(diagnostics) {
    diagnosticsList.replaceChildren();
    if (!Array.isArray(diagnostics) || diagnostics.length === 0) {
      diagnosticsSection.hidden = true;
      return;
    }
    diagnostics.forEach((diagnostic) => {
      const item = document.createElement("li");
      const message = document.createElement("p");
      const metadata = document.createElement("p");
      const span = field(diagnostic, "span");
      const start = field(span, "start");
      const end = field(span, "end");
      item.className = "diagnostic-item";
      message.textContent = asText(field(diagnostic, "message"), "The calculator returned an unstructured diagnostic.");
      metadata.className = "diagnostic-meta";
      metadata.textContent = Number.isInteger(start) && Number.isInteger(end)
        ? `${asText(field(diagnostic, "code"), "diagnostic")} · source bytes ${start}–${end}`
        : asText(field(diagnostic, "code"), "diagnostic");
      item.append(message, metadata);
      renderSuggestionButtons(item, field(diagnostic, "suggestions", "suggestion_candidates", "suggestionCandidates"));
      diagnosticsList.append(item);
    });
    diagnosticsSection.hidden = false;
  }

  function showEvaluation(structured) {
    const ok = structured.ok === true;
    hideError();
    resultCard.hidden = false;
    resultCard.dataset.outcome = ok ? "success" : "evaluation-error";
    resultEyebrow.textContent = ok ? "Evaluation result" : "Evaluation diagnostics";
    resultHeading.textContent = ok ? "Result" : "Expression could not be evaluated";
    resultState.textContent = ok ? "Complete" : "Needs attention";
    resultState.dataset.outcome = ok ? "success" : "evaluation-error";
    setText(displayValue, structured.display);
    setText(canonicalValue, structured.canonical);
    setJson(typedValue, structured.value === undefined ? null : structured.value);
    setJson(bindingsValue, structured.bindings === undefined ? {} : structured.bindings);
    setJson(profileValue, structured.profile === undefined ? null : structured.profile);
    setText(engineVersion, structured.engine_version);
    setText(catalogVersion, structured.catalog_version);
    setText(placeAliasCatalogVersion, structured.place_alias_catalog_version);
    renderInterpretations(structured);
    renderDiagnostics(structured.diagnostics);
  }

  function revealResultWhenNeeded() {
    if (resultCard.hidden) {
      return;
    }
    const bounds = resultCard.getBoundingClientRect();
    const viewportHeight = window.innerHeight || document.documentElement.clientHeight;
    if (bounds.top >= 0 && bounds.bottom <= viewportHeight) {
      return;
    }
    const reducedMotion = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    resultCard.scrollIntoView({ behavior: reducedMotion ? "auto" : "smooth", block: "nearest" });
  }

  async function evaluate() {
    const source = expression.value;
    if (!source.trim()) {
      showError("Enter an expression before evaluating.");
      setStatus("An expression is required.");
      expression.focus();
      return;
    }
    if (activeRequest) {
      activeRequest.abort();
    }
    const controller = new AbortController();
    activeRequest = controller;
    hideError();
    setBusy(true);
    setStatus("Sending calculator.evaluate to the local MCP runtime.");

    try {
      const structured = await callTool(EVALUATE_TOOL, { source }, true, controller.signal);
      if (activeRequest !== controller) {
        return;
      }
      showEvaluation(structured);
      window.requestAnimationFrame(revealResultWhenNeeded);
      setStatus(structured.ok === true ? "Evaluation complete." : "Evaluation completed with diagnostics.");
    } catch (error) {
      if (activeRequest !== controller) {
        return;
      }
      const message = error instanceof McpFailure
        ? error.message
        : error instanceof Error
          ? `Could not reach the local runtime: ${error.message}`
          : "Could not reach the local runtime.";
      if (!(error instanceof McpFailure)) {
        responseJson.textContent = "No HTTP response received.";
      }
      showError(message, error instanceof McpFailure ? error.payload : undefined);
      setStatus("Calculator request failed.");
    } finally {
      if (activeRequest === controller) {
        activeRequest = null;
        setBusy(false);
      }
    }
  }

  function loadExample(source) {
    expression.value = source;
    expression.focus();
    setStatus("Example loaded. Press Evaluate to use it.");
  }

  function appendReferenceItem(list, item, kind) {
    if (!isRecord(item)) {
      return;
    }
    const card = document.createElement("article");
    const heading = document.createElement("div");
    const name = document.createElement("span");
    const signature = document.createElement("code");
    const meta = document.createElement("p");
    const description = document.createElement("p");
    const example = optionalText(field(item, "example"));
    const aliases = field(item, "aliases", "symbols");
    const notation = kind === "operator" ? optionalText(field(item, "syntax")) : optionalText(field(item, "signature"));
    const itemName = optionalText(field(item, "name"));

    card.className = "reference-item";
    heading.className = "reference-item-heading";
    name.className = "reference-name";
    name.textContent = itemName
      ? (kind === "function" || kind === "place" ? itemName : humanize(itemName))
      : "Reference item";
    heading.append(name);
    if (notation) {
      signature.className = "reference-signature";
      signature.textContent = notation;
      heading.append(signature);
    }
    card.append(heading);

    if (Array.isArray(aliases) && aliases.length > 0) {
      meta.className = "reference-meta";
      meta.textContent = `${kind === "unit" ? "Aliases" : "Also"}: ${aliases.join(", ")}`;
      card.append(meta);
    }
    const detail = optionalText(field(item, "description", "canonical_time_zone"));
    if (detail) {
      description.className = "reference-description";
      description.textContent = detail;
      card.append(description);
    }
    if (example) {
      const button = document.createElement("button");
      const code = document.createElement("code");
      button.type = "button";
      button.className = "reference-example";
      button.setAttribute("aria-label", `Load example: ${example}`);
      code.textContent = example;
      button.append(code);
      button.addEventListener("click", () => loadExample(example));
      card.append(button);
    }
    list.append(card);
  }

  function appendReferenceSection(parent, title, items, kind) {
    if (!Array.isArray(items) || items.length === 0) {
      return;
    }
    const section = document.createElement("details");
    const heading = document.createElement("summary");
    const list = document.createElement("div");
    section.className = "reference-section";
    heading.textContent = title;
    list.className = "reference-list";
    items.forEach((item) => appendReferenceItem(list, item, kind));
    if (list.childElementCount === 0) {
      return;
    }
    section.append(heading, list);
    parent.append(section);
  }

  function renderReference(payload) {
    guideContent.replaceChildren();
    const meta = document.createElement("p");
    const versions = [
      optionalText(field(payload, "reference_version")),
      optionalText(field(payload, "profile_id")) && `profile ${field(payload, "profile_id")}`,
      optionalText(field(payload, "engine_version")) && `engine ${field(payload, "engine_version")}`,
      optionalText(field(payload, "catalog_version")) && `catalog ${field(payload, "catalog_version")}`,
      optionalText(field(payload, "tzdb_version")) && `tzdb ${field(payload, "tzdb_version")}`
    ].filter(Boolean);
    meta.className = "guide-meta";
    meta.textContent = versions.join(" · ");
    if (meta.textContent) {
      guideContent.append(meta);
    }

    const functions = field(payload, "functions");
    if (Array.isArray(functions)) {
      const byCategory = new Map();
      functions.forEach((item) => {
        const category = optionalText(field(item, "category")) || "Functions";
        const values = byCategory.get(category) || [];
        values.push(item);
        byCategory.set(category, values);
      });
      byCategory.forEach((items, category) => {
        appendReferenceSection(guideContent, humanize(category), items, "function");
      });
    }
    appendReferenceSection(guideContent, "Operators and notation", field(payload, "operators"), "operator");
    appendReferenceSection(guideContent, "Units", field(payload, "units"), "unit");
    appendReferenceSection(guideContent, "Time places", field(payload, "places"), "place");
    appendReferenceSection(guideContent, "Time place resolution", field(payload, "place_resolution_rules"), "rule");

    if (guideContent.childElementCount === 0) {
      const empty = document.createElement("p");
      empty.className = "guide-status";
      empty.textContent = "The local runtime returned an empty calculator reference.";
      guideContent.append(empty);
    }
    guideContent.hidden = false;
  }

  function setGuideStatus(message, tone) {
    guideStatus.textContent = message || "";
    guideStatus.hidden = !message;
    if (tone) {
      guideStatus.dataset.tone = tone;
    } else {
      delete guideStatus.dataset.tone;
    }
  }

  async function loadGuide() {
    if (reference) {
      renderReference(reference);
      return;
    }
    if (referenceRequest) {
      return referenceRequest;
    }
    setGuideStatus("Loading the local calculator reference…");
    referenceRequest = callTool(REFERENCE_TOOL, {}, false)
      .then((structured) => {
        reference = field(structured, "reference");
        if (!isRecord(reference)) {
          throw new McpFailure("The local runtime returned an invalid calculator reference.", structured);
        }
        setGuideStatus("");
        renderReference(reference);
      })
      .catch((error) => {
        const message = error instanceof Error ? error.message : "Could not load the local calculator reference.";
        setGuideStatus(message, "error");
      })
      .finally(() => {
        referenceRequest = null;
      });
    return referenceRequest;
  }

  function clearCalculator() {
    if (activeRequest) {
      activeRequest.abort();
      activeRequest = null;
    }
    setBusy(false);
    expression.value = "";
    hideError();
    resultCard.hidden = true;
    interpretationList.replaceChildren();
    diagnosticsList.replaceChildren();
    requestJson.textContent = "No request sent yet.";
    responseJson.textContent = "No response received yet.";
    setStatus("Source cleared.");
    expression.focus();
  }

  async function bootstrapBrowserSession() {
    try {
      const response = await fetch("/mcp/ui-session", {
        method: "POST",
        credentials: "same-origin",
        cache: "no-store",
        headers: { "Content-Type": "application/json" },
        body: "{}"
      });
      if (!response.ok) {
        const responseText = await response.text();
        throw new McpFailure(
          `The local runtime could not prepare a browser session (HTTP ${response.status}).`,
          responseText ? { raw_text: responseText } : undefined
        );
      }
      browserSessionReady = true;
      setStatus("Ready to evaluate.");
      if (guide.open) {
        void loadGuide();
      }
    } catch (error) {
      const message = error instanceof Error
        ? error.message
        : "Could not prepare a browser session.";
      showError(message, error instanceof McpFailure ? error.payload : undefined);
      setStatus("Browser session unavailable.");
    }
  }

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void evaluate();
  });

  expression.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void evaluate();
    }
  });

  clearButton.addEventListener("click", clearCalculator);
  guide.addEventListener("toggle", () => {
    if (guide.open) {
      void loadGuide();
    }
  });

  void bootstrapBrowserSession();
})();
