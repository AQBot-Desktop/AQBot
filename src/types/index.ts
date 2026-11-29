import type { SelectionToolbarSettings } from './selectionToolbar';
export * from './crashDiagnostics';
export * from './selectionToolbar';

// === Provider System ===
export type ProviderType =
  | 'openai'
  | 'openai_responses'
  | 'deepseek'
  | 'xai'
  | 'glm'
  | 'siliconflow'
  | 'anthropic'
  | 'gemini'
  | 'jina'
  | 'cohere'
  | 'voyage'
  | 'bedrock'
  | 'custom';

export interface ProviderConfig {
  id: string;
  name: string;
  provider_type: ProviderType;
  api_host: string;
  api_path: string | null;
  aws_region: string | null;
  enabled: boolean;
  models: Model[];
  keys: ProviderKey[];
  proxy_config: ProviderProxyConfig | null;
  custom_headers: string | null;
  icon: string | null;
  builtin_id: string | null;
  /** Custom gateway prefix for `prefix/model`; null derives it from the name. */
  gateway_prefix?: string | null;
  sort_order: number;
  created_at: number;
  updated_at: number;
}

export interface ProviderKey {
  id: string;
  provider_id: string;
  key_encrypted: string;
  key_prefix: string;
  enabled: boolean;
  last_validated_at: number | null;
  last_error: string | null;
  rotation_index: number;
  created_at: number;
}

export interface ProviderProxyConfig {
  proxy_type: string | null;
  proxy_address: string | null;
  proxy_port: number | null;
}

export interface BedrockCredentialInput {
  access_key_id: string;
  secret_access_key: string;
  session_token?: string | null;
}

export interface CreateProviderInput {
  name: string;
  provider_type: ProviderType;
  api_host: string;
  api_path?: string | null;
  aws_region?: string | null;
  enabled: boolean;
}

export interface UpdateProviderInput {
  name?: string;
  provider_type?: ProviderType;
  api_host?: string;
  api_path?: string | null;
  aws_region?: string | null;
  enabled?: boolean;
  proxy_config?: ProviderProxyConfig;
  custom_headers?: string | null;
  icon?: string | null;
  gateway_prefix?: string | null;
  sort_order?: number;
}

export interface DeepLinkProviderImportInput {
  name: string;
  baseurl: string;
  apikey: string;
  type: ProviderType;
}

export interface DeepLinkProviderImportResult {
  provider_id: string;
  provider_name: string;
  created_provider: boolean;
  added_key: boolean;
  reused_key: boolean;
}

export type ProviderImportStatus = 'ready' | 'add_key' | 'already_exists' | 'unsupported';

export interface ProviderImportCandidate {
  id: string;
  source_app: string;
  name: string;
  provider_type: ProviderType;
  api_host: string;
  api_path: string | null;
  key_prefix: string;
  models: string[];
  status: ProviderImportStatus;
  reason: string | null;
}

export interface ProviderImportBatchResult {
  created_count: number;
  added_key_count: number;
  reused_count: number;
  skipped_count: number;
  provider_ids: string[];
}

export interface ThirdPartyImportWarning {
  code: string;
  message: string;
  sourceId: string | null;
}

export interface ThirdPartyImportSummary {
  conversationCount: number;
  messageCount: number;
  fileCount: number;
  importableProviderCount: number;
  /** Cherry Studio assistants importable as roles */
  importableRoleCount?: number;
  skippedEmptyTopicCount: number;
  skippedEmptyAssistantCount?: number;
  duplicateConversationCount: number;
  duplicateRoleCount?: number;
  warnings: ThirdPartyImportWarning[];
}

export interface ThirdPartyImportOptions {
  importProviderKeys: boolean;
}

export interface ThirdPartyImportResult {
  importedConversationCount: number;
  importedMessageCount: number;
  importedFileCount: number;
  importedProviderCount: number;
  importedRoleCount?: number;
  skippedDuplicateConversationCount: number;
  skippedDuplicateRoleCount?: number;
  skippedEmptyAssistantCount?: number;
  warnings: ThirdPartyImportWarning[];
}

export type CherryStudioImportWarning = ThirdPartyImportWarning;
export type CherryStudioImportSummary = ThirdPartyImportSummary;
export type CherryStudioImportOptions = ThirdPartyImportOptions;
export type CherryStudioImportResult = ThirdPartyImportResult;

export interface ChatGptImportWarning {
  code: string;
  message: string;
  sourceId: string | null;
}

export interface ChatGptImportSummary {
  conversationCount: number;
  messageCount: number;
  skippedEmptyConversationCount: number;
  duplicateConversationCount: number;
  warnings: ChatGptImportWarning[];
}

export interface ChatGptImportResult {
  importedConversationCount: number;
  importedMessageCount: number;
  skippedDuplicateConversationCount: number;
  warnings: ChatGptImportWarning[];
}

// === Model System ===
export type ModelCapability = 'TextChat' | 'Vision' | 'FunctionCalling' | 'Reasoning' | 'RealtimeVoice';
export type ModelType = 'Chat' | 'Voice' | 'Embedding' | 'Image' | 'Rerank';
export type ModelMetadataSource = 'catalog' | 'provider' | 'heuristic' | 'default' | 'user';

export interface ModelMetadataState {
  schema_version: number;
  catalog_key: string | null;
  catalog_mode: string | null;
  model_type: ModelMetadataSource;
  capabilities: ModelMetadataSource;
  context_window: ModelMetadataSource;
  max_output_tokens: ModelMetadataSource;
  no_system_role: ModelMetadataSource;
  omit_sampling_params: ModelMetadataSource;
  reasoning_options: ModelMetadataSource;
}

export interface Model {
  provider_id: string;
  model_id: string;
  name: string;
  group_name?: string | null;
  model_type: ModelType;
  capabilities: ModelCapability[];
  context_window: number | null;
  max_output_tokens?: number | null;
  enabled: boolean;
  param_overrides: ModelParamOverrides | null;
  image_config?: ImageAdapterConfig | null;
  metadata_state?: ModelMetadataState | null;
  /** Gateway request aliases; requests using an alias are rewritten to model_id. */
  aliases?: string[];
  /** Packed custom icon: `emoji:`, `url:`, `file:`, `model:Id`, or `provider:Id`. */
  icon?: string | null;
}

export type ImageOperation = 'generate' | 'edit' | 'mask_edit';
export type ImageParameterKind = 'string' | 'number' | 'boolean' | 'select';

export interface ImageParameterDescriptor {
  key: string;
  kind: ImageParameterKind;
  default: unknown;
  options: unknown[];
  min: number | null;
  max: number | null;
}

export interface ImageModelDescriptor {
  adapter_id: string;
  operations: ImageOperation[];
  parameters: ImageParameterDescriptor[];
  max_batch_size: number;
  max_reference_images: number;
  warnings: ImageModelWarning[];
}

export interface ImageModelWarning {
  code: string;
  message: string;
  deadline: string | null;
  replacement_model_id: string | null;
}

export interface ImageAdapterConfig {
  adapter_id?: string | null;
  endpoint?: string | null;
  edit_endpoint?: string | null;
  poll_endpoint?: string | null;
  cancel_endpoint?: string | null;
  auth_mode?: 'bearer' | 'api_key_header' | 'query' | 'none';
  auth_header?: string | null;
  extra_body?: Record<string, unknown>;
  mapping?: Record<string, unknown>;
  poll_interval_secs?: number;
  timeout_secs?: number;
  operation_overrides?: ImageOperation[] | null;
  gemini_api_mode?: 'auto' | 'interactions' | 'generate_content' | 'predict';
  descriptor_override?: ImageModelDescriptor | null;
  /** Built-in parameter schema preset, e.g. `openai_gpt_image_2`. */
  param_profile?: string | null;
}

/** Built-in drawing parameter presets (must stay aligned with backend). */
export const IMAGE_PARAM_PROFILES = [
  'openai_gpt_image_2',
  'openai_gpt_image_legacy',
  'openai_dalle_2',
  'openai_dalle_3',
  'xai_imagine',
  'gemini_3_1_flash',
  'gemini_3_1_flash_lite',
  'gemini_3_pro',
  'gemini_2_5',
  'imagen_4',
  'imagen_4_ultra',
  'imagen_4_fast',
  'glm_image',
  'cogview',
  'siliconflow_kolors',
  'siliconflow_qwen',
  'siliconflow_qwen_edit',
] as const;

export type ImageParamProfileId = (typeof IMAGE_PARAM_PROFILES)[number];

export type ModelCatalogSourcePreference = 'builtin' | 'online';
export type ModelCatalogSource = 'builtin' | 'network' | 'cache' | 'unavailable';
export type ModelCatalogFreshness = 'fresh' | 'stale' | 'unknown';

export interface ModelCatalogStatus {
  configured_source: ModelCatalogSourcePreference;
  source: ModelCatalogSource;
  freshness: ModelCatalogFreshness;
  matched_context_windows: number;
  total_chat_models: number;
  matched_models: number;
  autofilled_fields: number;
  inferred_types: number;
  unsupported_models: number;
  checked_at: number | null;
  warning: string | null;
}

export interface RemoteModelSyncResult {
  candidates: ModelSyncCandidate[];
  catalog: ModelCatalogStatus;
}

export type ModelSyncStatus = 'synced' | 'local-only' | 'remote-only' | 'unsupported';

export interface ModelMetadataChange {
  field: string;
  previous: unknown;
  proposed: unknown;
  source: ModelMetadataSource;
}

export interface ModelSyncCandidate {
  proposed_model: Model;
  status: ModelSyncStatus;
  catalog_mode: string | null;
  inference_source: ModelMetadataSource;
  changes: ModelMetadataChange[];
  unsupported_reason: string | null;
}

export interface ModelParamOverrides {
  temperature?: number;
  max_tokens?: number;
  top_p?: number;
  frequency_penalty?: number;
  use_max_completion_tokens?: boolean;
  no_system_role?: boolean;
  omit_sampling_params?: boolean;
  force_max_tokens?: boolean;
  thinking_param_style?: string;
  reasoning_profile?: string;
  reasoning_options?: string[];
  reasoning_default?: string;
  extra_body?: Record<string, unknown>;
}

// === Conversation & Message ===
export type MessageRole = 'system' | 'user' | 'assistant' | 'tool';
export type ContextStrategy = 'smart_summary' | 'raw_truncate' | 'raw_strict';
export type MultiModelDisplayMode = 'tabs' | 'side-by-side' | 'stacked';
export type MultiModelContinuationMode = 'selected' | 'per_model';
export type MultiModelExecutionMode = 'parallel' | 'sequential';
export type MultiModelSideBySideWidthMode = 'fit' | 'scroll';
export const DEFAULT_MULTI_MODEL_SEQUENTIAL_INTERVAL_SECONDS = 3;
export const MAX_MULTI_MODEL_SEQUENTIAL_INTERVAL_SECONDS = 300;

export interface MultiModelTarget {
  providerId: string;
  modelId: string;
  /**
   * Per-target thinking override.
   * - omitted/undefined: follow the conversation's unified thinking setting
   * - null: use this model's default
   * - string: specified reasoning option key
   */
  thinkingLevel?: string | null;
}

export type MultiModelTargetRunState =
  | 'queued'
  | 'starting'
  | 'streaming'
  | 'complete'
  | 'error'
  | 'skipped';

export type MultiModelRunPhase = 'starting' | 'running' | 'waiting' | 'stopping';

export interface MultiModelTargetSnapshot {
  index: number;
  target: MultiModelTarget;
  state: MultiModelTargetRunState;
  streamId?: string;
  messageId?: string;
  error?: string;
}

export interface MultiModelRunSnapshot {
  runId: string;
  conversationId: string;
  parentMessageId: string | null;
  mode: MultiModelExecutionMode;
  intervalSeconds: number;
  phase: MultiModelRunPhase;
  nextStartAt: number | null;
  targets: MultiModelTargetSnapshot[];
}

export interface MultiModelRunEnvelope {
  conversationId: string;
  revision: number;
  activeRun: MultiModelRunSnapshot | null;
}

export type ConversationRunMode = 'chat' | 'agent' | 'multi-model';
export type ConversationRunPhase =
  | 'preparing'
  | 'streaming'
  | 'stopping'
  | 'complete'
  | 'error'
  | 'cancelled';

export interface ConversationRunSnapshot {
  conversationId: string;
  runId: string;
  streamId: string | null;
  messageId: string | null;
  mode: ConversationRunMode;
  phase: ConversationRunPhase;
  revision: number;
  content: string;
  thinking: string | null;
  pendingPermission: import('./agent').PermissionRequestEvent | null;
  pendingAsk: import('./agent').AskUserEvent | null;
}

export interface ConversationCategory {
  id: string;
  name: string;
  icon_type: string | null;
  icon_value: string | null;
  system_prompt: string | null;
  default_provider_id: string | null;
  default_model_id: string | null;
  default_temperature: number | null;
  default_max_tokens: number | null;
  default_top_p: number | null;
  default_frequency_penalty: number | null;
  sort_order: number;
  is_collapsed: boolean;
  created_at: number;
  updated_at: number;
}

export interface Conversation {
  id: string;
  title: string;
  model_id: string;
  provider_id: string;
  system_prompt: string | null;
  temperature: number | null;
  max_tokens: number | null;
  top_p: number | null;
  frequency_penalty: number | null;
  search_enabled: boolean;
  search_provider_id: string | null;
  thinking_budget: number | null;
  thinking_level?: string | null;
  enabled_mcp_server_ids: string[];
  enabled_knowledge_base_ids: string[];
  enabled_memory_namespace_ids: string[];
  /** Per-conversation multi-model layout. null = use the global default. */
  multi_model_display_mode_override: MultiModelDisplayMode | null;
  /** Ordered companion models for one-question-many-answers. Empty means single-model. */
  multi_model_targets: MultiModelTarget[];
  /** Follow-up history strategy for multi-model replies. */
  multi_model_continuation_mode: MultiModelContinuationMode;
  is_pinned: boolean;
  /** Null means the conversation is not pinned to the top tab bar. */
  tab_pin_order: number | null;
  is_archived: boolean;
  /** Legacy compatibility flag. Prefer context_strategy_override. */
  context_compression: boolean;
  /** Per-conversation strategy override. null = use the global default. */
  context_strategy_override: ContextStrategy | null;
  /** Per-conversation history message cap. null = use global default. ≥50 = unlimited. */
  context_message_limit: number | null;
  /**
   * Keep the last N compressible messages out of compression.
   * null = default (3). 0 = keep none.
   */
  compression_keep_last_n: number | null;
  category_id: string | null;
  parent_conversation_id: string | null;
  sort_order: number;
  mode?: 'chat' | 'agent' | 'role';
  message_count: number;
  created_at: number;
  updated_at: number;
}

export interface ToolCall {
  id: string;
  type: string;
  function: {
    name: string;
    arguments: string;
  };
}

export interface Message {
  id: string;
  conversation_id: string;
  role: MessageRole;
  content: string;
  provider_id: string | null;
  model_id: string | null;
  token_count: number | null;
  prompt_tokens?: number | null;
  completion_tokens?: number | null;
  attachments: Attachment[];
  thinking: string | null;
  tool_calls_json: string | null;
  tool_call_id: string | null;
  created_at: number;
  parent_message_id: string | null;
  version_index: number;
  is_active: boolean;
  status: 'complete' | 'partial' | 'error';
  tokens_per_second?: number | null;
  first_token_latency_ms?: number | null;
  /** Prompt tokens served from the provider's prompt cache (subset of prompt_tokens). */
  cache_read_tokens?: number | null;
  /** Prompt tokens written into the provider's prompt cache (subset of prompt_tokens). */
  cache_write_tokens?: number | null;
}

export interface MessagePage {
  messages: Message[];
  has_older: boolean;
  oldest_message_id: string | null;
  total_active_count: number;
}

export interface MessageWindow {
  messages: Message[];
  has_older: boolean;
  has_newer: boolean;
  oldest_message_id: string | null;
  newest_message_id: string | null;
  total_active_count: number;
}

export interface MessageSummary {
  id: string;
  role: Extract<MessageRole, 'user' | 'assistant'>;
  content_preview: string;
  provider_id: string | null;
  model_id: string | null;
  created_at: number;
  parent_message_id: string | null;
}

export interface ConversationStats {
  total_messages: number;
  total_user_messages: number;
  total_assistant_messages: number;
  total_prompt_tokens: number;
  total_completion_tokens: number;
  total_tokens: number;
  /** Null when no message in the conversation reported cache usage. */
  total_cache_read_tokens?: number | null;
  total_cache_miss_tokens?: number | null;
  avg_tokens_per_second: number | null;
  avg_first_token_latency_ms: number | null;
  avg_response_time_ms: number | null;
}

export interface Attachment {
  id: string;
  file_type: string;
  file_name: string;
  file_path: string;
  file_size: number;
  data?: string;
}

export interface AttachmentInput {
  file_name: string;
  file_type: string;
  file_size: number;
  data: string;
}

export interface ConversationSearchResult {
  conversation: Conversation;
  matched_message_preview: string | null;
}

export interface ConversationSummary {
  id: string;
  conversation_id: string;
  summary_text: string;
  compressed_until_message_id: string | null;
  /** Compression input text for viewing / retry. Absent on legacy summaries. */
  source_text?: string | null;
  token_count: number | null;
  model_used: string | null;
  created_at: number;
  updated_at: number;
}

export interface CompressionEvent {
  conversation_id: string;
  marker_message: Message;
  summary: ConversationSummary;
}

export interface ContextUsage {
  used_tokens: number;
  context_window: number | null;
  threshold_tokens: number | null;
  has_summary: boolean;
  compressed_until_message_id: string | null;
  messages_after_boundary: number;
  /** New strategy-aware fields. Optional while older backends remain supported. */
  effective_strategy?: ContextStrategy;
  raw_tokens?: number;
  sent_tokens?: number;
  excluded_message_count?: number;
  exclusion_reason?: string | null;
  overflow?: boolean;
}

export interface UpdateConversationInput {
  title?: string;
  provider_id?: string;
  model_id?: string;
  is_pinned?: boolean;
  is_archived?: boolean;
  system_prompt?: string;
  temperature?: number | null;
  max_tokens?: number | null;
  top_p?: number | null;
  frequency_penalty?: number | null;
  search_enabled?: boolean;
  search_provider_id?: string | null;
  thinking_budget?: number | null;
  thinking_level?: string | null;
  enabled_mcp_server_ids?: string[];
  enabled_knowledge_base_ids?: string[];
  enabled_memory_namespace_ids?: string[];
  /** Set null to clear the override and use the global default layout. */
  multi_model_display_mode_override?: MultiModelDisplayMode | null;
  multi_model_targets?: MultiModelTarget[];
  multi_model_continuation_mode?: MultiModelContinuationMode;
  /** Legacy compatibility flag. Prefer context_strategy_override. */
  context_compression?: boolean;
  /** Set null to clear the override and use the global default strategy. */
  context_strategy_override?: ContextStrategy | null;
  /** Set null to clear override and use global default. ≥50 = unlimited. */
  context_message_limit?: number | null;
  /** Set null to clear and use default keep-last-N (3). */
  compression_keep_last_n?: number | null;
  category_id?: string | null;
  mode?: 'chat' | 'agent' | 'role';
}

// === Gateway System ===
export interface GatewayStatus {
  last_start_error: string | null;
  is_running: boolean;
  listen_address: string;
  port: number;
  ssl_enabled: boolean;
  started_at: number | null;
  /** HTTPS listener port; `null` when SSL is disabled or not yet started. */
  https_port: number | null;
  /** When `true` the gateway redirects all HTTP traffic to HTTPS. */
  force_ssl: boolean;
}

export interface GatewayKey {
  id: string;
  name: string;
  key_hash: string;
  key_prefix: string;
  enabled: boolean;
  created_at: number;
  last_used_at: number | null;
  has_encrypted_key: boolean;
}

export interface CreateGatewayKeyResult {
  gateway_key: GatewayKey;
  plain_key: string;
}

export interface GatewayMetrics {
  total_requests: number;
  total_tokens: number;
  total_request_tokens: number;
  total_response_tokens: number;
  active_connections: number;
  today_requests: number;
  today_tokens: number;
  today_request_tokens: number;
  today_response_tokens: number;
}

export interface UsageByKey {
  key_id: string;
  key_name: string;
  request_count: number;
  token_count: number;
  request_tokens: number;
  response_tokens: number;
}

export interface UsageByProvider {
  provider_id: string;
  provider_name: string;
  request_count: number;
  token_count: number;
  request_tokens: number;
  response_tokens: number;
}

export interface UsageByDay {
  date: string;
  request_count: number;
  token_count: number;
  request_tokens: number;
  response_tokens: number;
}

export interface ConnectedProgram {
  key_id: string;
  key_name: string;
  key_prefix: string;
  today_requests: number;
  today_tokens: number;
  today_request_tokens: number;
  today_response_tokens: number;
  last_active_at: number | null;
  is_active: boolean;
}

export interface GatewayStats {
  total_requests: number;
  active_connections: number;
  uptime_seconds: number;
  requests_per_minute: number;
}

export interface GatewaySettings {
  listen_address: string;
  port: number;
  load_balance_strategy: 'round_robin';
}

// === Settings ===
export const DEFAULT_MCP_TOOL_LOOP_MAX_ITERATIONS = 100;
export const DEFAULT_AGENT_WORKSPACE_NAME_STRATEGY = 'uuid';
export const DEFAULT_AGENT_WORKSPACE_DATETIME_FORMAT = 'YYYY-MM-DD-HH-mm-ss';
export const CHAT_INPUT_ACTIONS_SCALE_MIN = 50;
export const CHAT_INPUT_ACTIONS_SCALE_MAX = 150;
export const CHAT_INPUT_ACTIONS_SCALE_STEP = 10;
export const DEFAULT_CHAT_INPUT_ACTIONS_SCALE = 100;

export function normalizeChatInputActionsScale(
  value: number | string | null | undefined,
): number {
  const numericValue = typeof value === 'number'
    ? value
    : Number(value ?? DEFAULT_CHAT_INPUT_ACTIONS_SCALE);
  if (!Number.isFinite(numericValue)) return DEFAULT_CHAT_INPUT_ACTIONS_SCALE;
  const steppedValue = Math.round(numericValue / CHAT_INPUT_ACTIONS_SCALE_STEP)
    * CHAT_INPUT_ACTIONS_SCALE_STEP;
  return Math.min(
    CHAT_INPUT_ACTIONS_SCALE_MAX,
    Math.max(CHAT_INPUT_ACTIONS_SCALE_MIN, steppedValue),
  );
}

export type AgentWorkspaceNameStrategy =
  | 'uuid'
  | 'conversation_id'
  | 'created_timestamp'
  | 'created_datetime';
export type ChatMessageAreaStyle = 'none' | 'background' | 'border';
export type SettingsSidebarDensity = 'compact' | 'standard' | 'spacious';
export type FontSmoothing = 'auto' | 'antialiased';
export type TrayIconStyle = 'color' | 'monochrome';

/** Toggleable title bar action icons (settings is always visible). */
export type TitlebarIconId =
  | 'pin'
  | 'theme'
  | 'language'
  | 'backup'
  | 'github'
  | 'update'
  | 'reload'
  | 'settings';

export type TitlebarToggleableIconId = Exclude<TitlebarIconId, 'settings'>;

/** Per-icon visibility; missing key or true = visible, false = hidden. */
export type TitlebarIconVisibility = Partial<Record<TitlebarToggleableIconId, boolean>>;

export interface AppSettings {
  language: string;
  theme_mode: string;
  primary_color: string;
  border_radius: number;
  auto_start: boolean;
  show_on_start: boolean;
  minimize_to_tray: boolean;
  font_size: number;
  settings_sidebar_density: SettingsSidebarDensity;
  font_weight: number;
  font_family: string;
  font_style: string;
  font_smoothing: FontSmoothing;
  code_font_family: string;
  chat_font_size: number;
  chat_line_height: number;
  chat_font_family: string;
  chat_font_weight: number;
  chat_font_style: string;
  chat_input_actions_scale: number;
  bubble_style: string;
  chat_user_message_area_style: ChatMessageAreaStyle;
  chat_user_message_area_light_color: string;
  chat_user_message_area_dark_color: string;
  chat_user_message_area_border_width: number;
  chat_ai_message_area_style: ChatMessageAreaStyle;
  chat_ai_message_area_light_color: string;
  chat_ai_message_area_dark_color: string;
  chat_ai_message_area_border_width: number;
  code_theme: string;
  code_theme_light: string;
  default_provider_id: string | null;
  default_model_id: string | null;
  default_temperature: number | null;
  default_max_tokens: number | null;
  default_top_p: number | null;
  default_frequency_penalty: number | null;
  default_context_count: number | null;
  /** Default context handling strategy for conversations without an override. */
  default_context_strategy: ContextStrategy;
  /** Auto-generate/overwrite the conversation title after the first message. Off keeps the creation title until manual rename or manual title regeneration. */
  auto_generate_title: boolean;
  title_summary_provider_id: string | null;
  title_summary_model_id: string | null;
  title_summary_temperature: number | null;
  title_summary_max_tokens: number | null;
  title_summary_top_p: number | null;
  title_summary_frequency_penalty: number | null;
  title_summary_context_count: number | null;
  title_summary_prompt: string | null;
  compression_provider_id: string | null;
  compression_model_id: string | null;
  compression_temperature: number | null;
  compression_max_tokens: number | null;
  compression_top_p: number | null;
  compression_frequency_penalty: number | null;
  compression_prompt: string | null;
  /** Global default keep-last-N when compressing. null → 3. Per-conversation override wins. */
  default_compression_keep_last_n: number | null;
  model_catalog_source: ModelCatalogSourcePreference;
  proxy_type: string | null;
  proxy_address: string | null;
  proxy_port: number | null;
  global_shortcut: string;
  shortcut_toggle_current_window: string;
  shortcut_toggle_all_windows: string;
  shortcut_close_window: string;
  shortcut_new_conversation: string;
  shortcut_send_message: string;
  shortcut_open_settings: string;
  shortcut_toggle_model_selector: string;
  shortcut_toggle_chat_sidebar: string;
  shortcut_fill_last_message: string;
  shortcut_clear_context: string;
  shortcut_clear_conversation_messages: string;
  shortcut_toggle_gateway: string;
  shortcut_toggle_mode: string;
  gateway_auto_start: boolean;
  gateway_listen_address: string;
  gateway_port: number;
  gateway_ssl_enabled: boolean;
  gateway_ssl_mode: string;
  gateway_ssl_cert_path: string | null;
  gateway_ssl_key_path: string | null;
  gateway_ssl_port: number;
  gateway_force_ssl: boolean;
  /** When true, pool same model id/alias across providers and fail over. */
  gateway_auto_model_routing?: boolean;
  /** When true, /v1/models always lists model ids as `provider/model`. */
  gateway_model_provider_prefix?: boolean;
  // Desktop integration
  always_on_top?: boolean;
  tray_enabled?: boolean;
  /** macOS menu-bar icon appearance. Ignored on Windows and Linux. */
  tray_icon_style: TrayIconStyle;
  tray_icon_file_id: string | null;
  /** When true, the same custom image also replaces the running Dock / taskbar icon. */
  use_tray_icon_as_app_icon: boolean;
  global_shortcuts_enabled?: boolean;
  shortcut_registration_logs_enabled?: boolean;
  shortcut_trigger_toast_enabled?: boolean;
  notifications_enabled?: boolean;
  mini_window_enabled?: boolean;
  start_minimized?: boolean;
  close_to_tray?: boolean;
  release_webview_on_tray?: boolean;
  confirm_on_quit?: boolean;
  notify_backup?: boolean;
  notify_import?: boolean;
  notify_errors?: boolean;
  // WebDAV sync settings
  webdav_host?: string | null;
  webdav_username?: string | null;
  webdav_path?: string | null;
  webdav_accept_invalid_certs?: boolean;
  webdav_sync_enabled?: boolean;
  webdav_sync_interval_minutes?: number;
  webdav_max_remote_backups?: number;
  webdav_include_documents?: boolean;
  // S3 sync settings
  s3_bucket?: string | null;
  s3_region?: string | null;
  s3_endpoint?: string | null;
  s3_prefix?: string | null;
  s3_force_path_style?: boolean;
  s3_use_default_credentials?: boolean;
  s3_sync_enabled?: boolean;
  s3_sync_interval_minutes?: number;
  s3_max_remote_backups?: number;
  s3_include_documents?: boolean;
  last_selected_conversation_id?: string | null;
  /** Custom documents root override (overrides ~/Documents/aqbot/) */
  documents_root_override?: string | null;
  /** Automatically check for app updates on startup and periodically. Default: true */
  auto_check_update?: boolean;
  /** Auto update check interval in minutes (default 60, min 1) */
  update_check_interval?: number;
  /** Global system prompt fallback — used when a conversation has no custom system prompt */
  default_system_prompt?: string | null;
  /** Chat minimap / navigation overlay */
  chat_minimap_enabled?: boolean;
  chat_minimap_style?: 'faq' | 'sticky';
  /** Collapse the chat page's secondary conversation sidebar. Default: false */
  chat_sidebar_collapsed?: boolean;
  /** Inherit current conversation capability preferences when creating a new conversation. Default: true */
  inherit_conversation_preferences_on_create?: boolean;
  /** Show conversation tabs in the main window title bar. Default: false */
  conversation_tabs_enabled?: boolean;
  /** Timeout before the first chat stream packet in seconds. 0 disables. */
  chat_stream_first_packet_timeout_secs?: number;
  /** Timeout between chat stream packets in seconds. 0 disables. */
  chat_stream_idle_timeout_secs?: number;
  /** Maximum provider/tool iterations in one MCP tool loop. Default: 100. */
  mcp_tool_loop_max_iterations?: number;
  /** Parse PDF/DOC/DOCX attachments and send extracted text to the model. Default: false */
  document_attachment_reading_enabled?: boolean;
  /** Include Image models in the conversation model selector. Default: false */
  show_image_models_in_model_selector?: boolean;
  /** Multi-model response display mode */
  multi_model_display_mode?: MultiModelDisplayMode;
  /** Global multi-model run strategy. Default: parallel. */
  multi_model_execution_mode?: MultiModelExecutionMode;
  /** Delay in seconds after a sequential target settles before starting the next. Default: 3. */
  multi_model_sequential_interval_seconds?: number;
  /** Main-window side-by-side width: fit all columns, or keep a readable width and scroll. */
  multi_model_side_by_side_width_mode?: MultiModelSideBySideWidthMode;
  /** Independent-window side-by-side width: fit all columns, or keep a readable width and scroll. */
  multi_model_popout_side_by_side_width_mode?: MultiModelSideBySideWidthMode;
  /** Render user messages as Markdown (like AI messages). Default: false */
  render_user_markdown?: boolean;
  /** Agent default workspace root. Null uses ~/.aqbot/workspace. */
  agent_workspace_root?: string | null;
  /** Agent workspace subdirectory naming strategy. Default: uuid. */
  agent_workspace_name_strategy?: AgentWorkspaceNameStrategy;
  /** Agent workspace datetime naming format. Default: YYYY-MM-DD-HH-mm-ss. */
  agent_workspace_datetime_format?: string | null;
  /** Agent bash/sh executable path. Null uses PATH auto-detection. */
  agent_bash_path?: string | null;
  /** When false, the conversation Agent keeps the historical full tool registry. */
  agent_allowed_tools_enabled?: boolean;
  /** Selected built-in tools and Skill. Ignored while the whitelist is off. */
  agent_allowed_tools?: string[];
  /** Cross-application text-selection toolbar. */
  selection_toolbar: SelectionToolbarSettings;
  /**
   * Title bar action icon visibility. Missing keys default to visible.
   * The settings icon cannot be hidden and is not stored here.
   */
  titlebar_icon_visibility?: TitlebarIconVisibility;
  /** Custom prompt for model availability tests. null/blank uses the official default. */
  model_test_prompt?: string | null;
}

export type ModelTestKind = 'chat' | 'embedding' | 'rerank';
export type ModelTestStatus =
  | 'passed'
  | 'incomplete'
  | 'failed'
  | 'timeout'
  | 'cancelled'
  | 'unsupported';

export interface AdapterTestKinds {
  provider_type: string;
  kinds: ModelTestKind[];
}

export interface ModelTestConfig {
  default_prompt: string;
  max_prompt_chars: number;
  timeout_secs: number;
  adapter_kinds: AdapterTestKinds[];
}

export interface ModelTestResult {
  test_id: string;
  provider_id: string;
  model_id: string;
  status: ModelTestStatus;
  first_text_ms: number | null;
  total_ms: number | null;
  checked_at: number;
  response_preview: string | null;
  error_code: string | null;
  error_detail: string | null;
}

export type ModelTestProgressEvent =
  | { type: 'registered'; test_id: string }
  | { type: 'request_started'; test_id: string }
  | { type: 'first_text'; test_id: string; first_text_ms: number };

// === Streaming ===
export interface ChatStreamChunk {
  content: string | null;
  thinking: string | null;
  tool_calls: ToolCall[] | null;
  done: boolean;
  is_final?: boolean | null;
  usage: TokenUsage | null;
}

export interface ChatStreamEvent {
  conversation_id: string;
  message_id: string;
  stream_id?: string | null;
  model_id?: string;
  provider_id?: string;
  chunk: ChatStreamChunk;
}

export interface ChatStreamErrorEvent {
  conversation_id: string;
  message_id: string;
  stream_id?: string | null;
  model_id?: string;
  provider_id?: string;
  error: string;
  kind?: 'first_packet_timeout' | 'idle_timeout' | 'provider_error' | 'empty_response' | string;
  timeout_secs?: number;
}

export interface TokenUsage {
  prompt_tokens: number;
  completion_tokens: number;
  total_tokens: number;
}

// === Voice ===
export type VoiceSessionState = 'Idle' | 'Connecting' | 'Connected' | 'Speaking' | 'Listening' | 'Disconnecting';

export type AudioEncoding = 'Pcm16' | 'Opus';

export interface AudioFormat {
  sample_rate: number;
  channels: number;
  encoding: AudioEncoding;
}

export interface RealtimeConfig {
  model_id: string;
  voice: string | null;
  audio_format: AudioFormat;
}

// === UI State ===
export type PageKey = 'chat' | 'drawing' | 'knowledge' | 'memory' | 'gateway' | 'files' | 'settings' | 'skills' | 'roles' | 'agent';

// === Drawing ===
export type DrawingModelId = string;
export type DrawingAction = 'generate' | 'reference_generate' | 'edit' | 'mask_edit';
export type DrawingStatus = 'running' | 'succeeded' | 'failed' | 'cancelled' | 'stopped';
export type DrawingQuality = 'low' | 'medium' | 'high' | 'standard' | 'hd' | 'auto';
export type DrawingOutputFormat = 'png' | 'jpeg' | 'webp';
export type DrawingBackground = 'auto' | 'opaque' | 'transparent';
export type DrawingReferenceImageMode = 'multipart' | 'base64';
export type DrawingReferenceImageFormat = 'object' | 'string';

export interface DrawingSettings {
  providerId: string;
  modelId: DrawingModelId;
  size: string;
  quality: DrawingQuality;
  outputFormat: DrawingOutputFormat;
  background: DrawingBackground;
  outputCompression?: number;
  referenceImageMode: DrawingReferenceImageMode;
  referenceImageFormat: DrawingReferenceImageFormat;
  referenceImageParamName: string;
  n: number;
  generationApiPath: string;
  editApiPath: string;
  parameters?: Record<string, unknown>;
  parametersByTarget?: Record<string, Record<string, unknown>>;
}

export interface DrawingTarget {
  provider_id: string;
  provider_name: string;
  model_id: string;
  model_name: string;
  adapter_id: string;
  descriptor: ImageModelDescriptor;
}

export interface DrawingTargetCatalog {
  targets: DrawingTarget[];
  unavailable_reasons: string[];
}

export interface DrawingStoredFile {
  id: string;
  original_name: string;
  mime_type: string;
  size_bytes: number;
  storage_path: string;
}

export interface DrawingImage {
  id: string;
  generation_id: string;
  stored_file_id: string;
  storage_path: string;
  mime_type: string;
  width: number | null;
  height: number | null;
  revised_prompt: string | null;
  created_at: number;
}

export interface DrawingGeneration {
  id: string;
  parent_generation_id: string | null;
  provider_id: string;
  key_id: string;
  model_id: DrawingModelId | string;
  api_kind: 'image_api';
  action: DrawingAction;
  prompt: string;
  parameters_json: string;
  reference_file_ids_json: string;
  source_image_ids_json: string;
  mask_file_id: string | null;
  status: DrawingStatus;
  error_message: string | null;
  response_id: string | null;
  usage_json: string | null;
  adapter_id?: string | null;
  adapter_config_snapshot?: string | null;
  remote_task_id?: string | null;
  remote_status?: string | null;
  opaque_state_json?: string | null;
  poll_count?: number;
  consecutive_errors?: number;
  last_polled_at?: number | null;
  deadline_at?: number | null;
  created_at: number;
  completed_at: number | null;
  images: DrawingImage[];
  reference_files?: DrawingStoredFile[];
  source_images?: DrawingImage[];
  mask_file?: DrawingStoredFile | null;
}

export interface DrawingGenerateInput {
  provider_id: string;
  model_id: DrawingModelId;
  prompt: string;
  size: string;
  quality: DrawingQuality;
  output_format: DrawingOutputFormat;
  background: DrawingBackground;
  output_compression?: number;
  n: number;
  reference_image_mode: DrawingReferenceImageMode;
  reference_image_format: DrawingReferenceImageFormat;
  reference_image_param_name: string;
  generation_api_path?: string;
  edit_api_path?: string;
  reference_file_ids: string[];
  parameters?: Record<string, unknown>;
}

export interface DrawingEditInput extends DrawingGenerateInput {
  source_image_id: string;
}

export interface DrawingMaskEditInput extends DrawingEditInput {
  mask_file_id: string;
}
export type SettingsSection = 'providers' | 'defaultModel' | 'conversationSettings' | 'general' | 'display' | 'proxy' | 'shortcuts' | 'data' | 'storage' | 'about' | 'searchProviders' | 'mcpServers' | 'backup' | 'selectionToolbar' | 'acpAgents' | 'localModels';

// === Files Module ===
export type FileCategory = 'images' | 'files';

export type FileSortKey = 'createdAt' | 'size' | 'name';

export interface FileRow {
  id: string;
  /** Raw stored_files.id used by the read-only aqbot-media protocol. */
  storedFileId?: string;
  name: string;
  path: string;
  storagePath?: string;
  size?: number;
  createdAt?: string;
  category?: FileCategory;
  hasThumbnail?: boolean;
  previewUrl?: string;
  missing?: boolean;
}

export interface FilesPageEntry {
  id: string;
  storedFileId?: string | null;
  sourceKind: string;
  category: FileCategory;
  displayName: string;
  path: string;
  storagePath?: string | null;
  sizeBytes: number;
  createdAt: string;
  missing: boolean;
  previewUrl?: string | null;
}

// ── Skills ─────────────────────────────────────────────────────────────
export interface Skill {
  name: string;
  description: string;
  author?: string;
  version?: string;
  source: 'builtin' | 'aqbot' | 'codex' | 'claude' | 'agents' | 'project';
  sourcePath: string;
  enabled: boolean;
  hasUpdate: boolean;
  userInvocable: boolean;
  argumentHint?: string;
  whenToUse?: string;
  group?: string;
}

export interface SkillDetail {
  info: Skill;
  content: string;
  files: string[];
  manifest?: SkillManifest;
}

export interface SkillManifest {
  sourceKind: string;
  sourceRef?: string;
  branch?: string;
  commit?: string;
  installedAt: string;
  installedVia?: string;
}

export interface MarketplaceSkill {
  name: string;
  description: string;
  repo: string;
  skillId?: string;
  installRef?: string;
  stars: number;
  installs: number;
  installed: boolean;
}

export interface SkillUpdateInfo {
  name: string;
  currentCommit: string;
  latestCommit: string;
  sourceRef: string;
}

export interface SkillAvailabilityReason {
  code: string;
  params: Record<string, string>;
}

export interface SkillInspectItem {
  name: string;
  description: string;
  source: string;
  sourcePath: string;
  enabled: boolean;
  disableModelInvocation: boolean;
  userInvocable: boolean;
  group?: string;
  effective: boolean;
  effectiveSourcePath?: string | null;
  callable: boolean;
  reasons: SkillAvailabilityReason[];
}

export interface SkillInspectScanError {
  path: string;
  code: string;
  message: string;
  line?: number | null;
  column?: number | null;
}

export interface SkillInspectReport {
  items: SkillInspectItem[];
  scanErrors: SkillInspectScanError[];
  skillToolAllowed: boolean;
}

export interface RoleOpeningQuestion {
  title: string | null;
  content: string;
}

export interface RoleModelBinding {
  provider_id: string;
  model_id: string;
}

export interface Role {
  model_bindings?: RoleModelBinding[];
  id: string;
  name: string;
  description: string | null;
  system_prompt: string;
  opening_message: string | null;
  opening_questions: RoleOpeningQuestion[];
  tags: string[];
  avatar: string | null;
  avatar_type: string | null;
  avatar_value: string | null;
  temperature: number | null;
  top_p: number | null;
  enabled_mcp_server_ids: string[];
  enabled_skill_names: string[];
  enabled_knowledge_base_ids: string[];
  enabled_memory_namespace_ids: string[];
  source_kind: string;
  source_ref: string | null;
  created_at: number;
  updated_at: number;
}

export interface CreateRoleInput {
  model_bindings?: RoleModelBinding[];
  name: string;
  description?: string | null;
  system_prompt: string;
  opening_message?: string | null;
  opening_questions: RoleOpeningQuestion[];
  tags: string[];
  avatar?: string | null;
  avatar_type?: string | null;
  avatar_value?: string | null;
  temperature?: number | null;
  top_p?: number | null;
  enabled_mcp_server_ids?: string[];
  enabled_skill_names?: string[];
  enabled_knowledge_base_ids?: string[];
  enabled_memory_namespace_ids?: string[];
  source_kind?: string | null;
  source_ref?: string | null;
}

export interface UpdateRoleInput {
  model_bindings?: RoleModelBinding[];
  name?: string;
  description?: string | null;
  system_prompt?: string;
  opening_message?: string | null;
  opening_questions?: RoleOpeningQuestion[];
  tags?: string[];
  avatar?: string | null;
  avatar_type?: string | null;
  avatar_value?: string | null;
  temperature?: number | null;
  top_p?: number | null;
  enabled_mcp_server_ids?: string[];
  enabled_skill_names?: string[];
  enabled_knowledge_base_ids?: string[];
  enabled_memory_namespace_ids?: string[];
}

export interface MarketplaceRole {
  id: string;
  name: string;
  description: string | null;
  tags: string[];
  avatar: string | null;
  avatar_type: string | null;
  avatar_value: string | null;
  temperature: number | null;
  top_p: number | null;
  source_kind: string;
  source_ref: string;
  marketplace_source: string;
  installed: boolean;
}

export interface RoleMarketplaceSource {
  id: string;
  name: string;
  default: boolean;
}

// Phase-2 type modules
export * from './search';
export * from './mcp';
export * from './knowledge';
export * from './memory';
export * from './artifact';
export * from './backup';
export * from './workspace';
export * from './agent';
