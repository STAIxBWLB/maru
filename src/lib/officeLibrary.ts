import { listMaruRules, listMaruTemplates, readMaruRule, readMaruTemplate } from "./maruDir";
import { splitFrontmatter } from "./wikilinks";

export type DocumentCategory =
  | "formal_report"
  | "admin_approval"
  | "evidence_certification"
  | "operational";

export interface TemplateSummary {
  id: string;
  slug: string;
  title: string;
  version: number;
  document_type_code: string;
  document_type_category: DocumentCategory;
  business_unit_slug?: string | null;
  source: "hwp_cli_skill" | "hwpx_skill" | "work_repo" | "vocational_ssot" | "manual";
  hwpx_template_key?: string | null;
  summary?: string | null;
  updated_at: string;
}

export interface TemplateAsset {
  id: string;
  role: string;
  filename: string;
  sort_order: number;
  blob_id: string;
}

export interface Template extends TemplateSummary {
  body_markdown: string;
  frontmatter_schema: Record<string, unknown>;
  assets: TemplateAsset[];
  is_current: boolean;
  created_at: string;
}

export interface GuidelineSummary {
  id: string;
  slug: string;
  title: string;
  scope: "global" | "business_unit" | "document_type";
  business_unit_slug?: string | null;
  document_type_code?: string | null;
  applies_to_categories: string[];
  version: number;
  updated_at: string;
}

export interface Guideline extends GuidelineSummary {
  body_markdown: string;
  is_current: boolean;
  created_at: string;
}

interface FetchOptions {
  workspaceRoot: string;
}

export interface TemplateListOptions extends FetchOptions {
  documentType?: string;
  businessUnit?: string;
  category?: DocumentCategory;
}

export interface GuidelineListOptions extends FetchOptions {
  scope?: "global" | "business_unit" | "document_type";
  businessUnit?: string;
  documentType?: string;
}

function documentCategory(documentType: string): DocumentCategory {
  const value = documentType.toLowerCase();
  // Match the known-code table in ops_catalog::scan::category_for_doc_type.
  switch (value) {
    case "business-plan":
    case "annual-report":
    case "interim-report":
    case "quarterly-report":
    case "monthly-report":
    case "self-evaluation":
    case "final-report":
      return "formal_report";
    case "internal-approval":
    case "external-dispatch":
    case "expense-request":
    case "procurement-request":
    case "official-letter":
      return "admin_approval";
    case "evidence-receipt":
    case "evidence-contract":
    case "evidence-invoice":
    case "evidence-payment":
    case "evidence-attendance":
    case "evidence-certificate":
    case "certification-bundle":
      return "evidence_certification";
    case "meeting-minutes":
    case "trip-plan":
    case "trip-report":
    case "event-plan":
    case "event-report":
    case "mou":
    case "change-request":
    case "proposal":
    case "spec":
    case "guide":
    case "readme":
      return "operational";
  }
  if (/report|plan|proposal|보고|계획|제안/.test(value)) return "formal_report";
  if (/approval|admin|결재|공문/.test(value)) return "admin_approval";
  if (/evidence|cert|증빙|인증/.test(value)) return "evidence_certification";
  return "operational";
}

function templateSummary(
  entry: Awaited<ReturnType<typeof listMaruTemplates>>[number],
): TemplateSummary {
  const documentType = entry.docType ?? entry.name;
  return {
    id: entry.name,
    slug: entry.name,
    title: entry.title,
    version: 1,
    document_type_code: documentType,
    document_type_category: documentCategory(documentType),
    business_unit_slug: null,
    source: "manual",
    hwpx_template_key: null,
    summary: entry.origin,
    updated_at: entry.updatedAt ?? "",
  };
}

function guidelineScope(scope: string | null): GuidelineSummary["scope"] {
  if (scope === "business_unit" || scope === "document_type") return scope;
  return "global";
}

function guidelineSummary(
  entry: Awaited<ReturnType<typeof listMaruRules>>[number],
): GuidelineSummary {
  return {
    id: entry.name,
    slug: entry.name,
    title: entry.title,
    scope: guidelineScope(entry.scope),
    business_unit_slug: null,
    document_type_code: null,
    applies_to_categories: [],
    version: 1,
    updated_at: entry.updatedAt ?? "",
  };
}

function markdownBody(content: string): string {
  const [frontmatter, body] = splitFrontmatter(content);
  // Empty lines go, the indentation of the first line stays.
  return frontmatter ? body.replace(/^\s*\n/, "") : body;
}

export async function fetchTemplates(opts: TemplateListOptions): Promise<TemplateSummary[]> {
  const templates = (await listMaruTemplates(opts.workspaceRoot)).map(templateSummary);
  return templates.filter((template) => {
    if (opts.category && template.document_type_category !== opts.category) return false;
    if (opts.documentType && template.document_type_code !== opts.documentType) return false;
    if (opts.businessUnit && template.business_unit_slug !== opts.businessUnit) return false;
    return true;
  });
}

export async function fetchTemplate(idOrSlug: string, opts: FetchOptions): Promise<Template> {
  const entries = await listMaruTemplates(opts.workspaceRoot);
  const entry = entries.find((item) => item.name === idOrSlug);
  if (!entry) throw new Error(`Local template not found: ${idOrSlug}. Add a template under <workspace>/.maru/templates or choose an available workspace template.`);
  const summary = templateSummary(entry);
  const content = await readMaruTemplate(opts.workspaceRoot, entry.name);
  return {
    ...summary,
    body_markdown: markdownBody(content),
    frontmatter_schema: {},
    assets: [],
    is_current: true,
    created_at: summary.updated_at,
  };
}

export async function fetchGuidelines(opts: GuidelineListOptions): Promise<GuidelineSummary[]> {
  const rules = (await listMaruRules(opts.workspaceRoot))
    .filter((rule) => rule.enabled)
    .map(guidelineSummary);
  return rules.filter((guideline) => {
    if (opts.scope && guideline.scope !== opts.scope) return false;
    if (opts.businessUnit && guideline.business_unit_slug !== opts.businessUnit) return false;
    if (opts.documentType && guideline.document_type_code !== opts.documentType) return false;
    return true;
  });
}

export async function fetchGuideline(idOrSlug: string, opts: FetchOptions): Promise<Guideline> {
  const rule = await readMaruRule(opts.workspaceRoot, idOrSlug);
  const entries = await listMaruRules(opts.workspaceRoot);
  const summary = guidelineSummary(entries.find((entry) => entry.name === idOrSlug) ?? {
    name: rule.name,
    title: rule.title,
    scope: null,
    origin: null,
    updatedAt: null,
    enabled: rule.enabled,
  });
  return {
    ...summary,
    body_markdown: markdownBody(rule.content),
    is_current: rule.enabled,
    created_at: summary.updated_at,
  };
}

export function defaultMaruDocType(template: TemplateSummary | null): string {
  if (!template) return "reference";
  switch (template.document_type_category) {
    case "formal_report":
      return "report";
    case "admin_approval":
      return "approval";
    case "evidence_certification":
      return "evidence";
    case "operational":
      switch (template.document_type_code) {
        case "meeting-minutes":
          return "meeting";
        case "trip-plan":
        case "trip-report":
          return "trip";
        case "mou":
          return "collaboration";
        default:
          return "reference";
      }
  }
}

export function renderTemplateBody(template: Template, hint = "내용 입력"): string {
  return template.body_markdown.replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (_, name) => {
    const label = String(name).trim();
    return `<!-- ${label}: ${hint} -->`;
  });
}
