/*
 * Golden-path templates, rendered by the real scaffolder.
 *
 * Every Template under catalog/templates is executed through the scaffolder's
 * dry-run endpoint (the same NunjucksWorkflowRunner, fetch:template and filters
 * a real run uses). The rendered repository is checked here; set
 * GOLDEN_PATH_RENDER_DIR to keep it for the language and Terraform stage
 * (catalog/templates/scripts/test-golden-paths.sh).
 */
import {
  mockCredentials,
  mockServices,
  startTestBackend,
} from '@backstage/backend-test-utils';
import { catalogServiceMock } from '@backstage/plugin-catalog-node/testUtils';
import scaffolderPlugin from '@backstage/plugin-scaffolder-backend';
import githubScaffolderModule from '@backstage/plugin-scaffolder-backend-module-github';
import { templateEntityV1beta3Validator } from '@backstage/plugin-scaffolder-common';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { AddressInfo } from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { parse, parseAllDocuments } from 'yaml';

type Json = Record<string, any>;
type RenderedFile = {
  path: string;
  base64Content: string;
  executable?: boolean;
};

const templatesDir = path.resolve(__dirname, '../../../../catalog/templates');
const skippedDirectories = new Set([
  'node_modules',
  'target',
  '.terraform',
  'dist',
]);
const renderDir = process.env.GOLDEN_PATH_RENDER_DIR;

function walk(dir: string, base = dir): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return skippedDirectories.has(entry.name) ? [] : walk(full, base);
    }
    return [path.relative(base, full)];
  });
}

function templateFiles(): string[] {
  return fs
    .readdirSync(templatesDir)
    .filter(name => name.endsWith('.yaml') && name !== 'all.yaml')
    .sort();
}

function loadTemplate(file: string): Json {
  return parse(fs.readFileSync(path.join(templatesDir, file), 'utf8'));
}

const directoryContents = walk(templatesDir).map(relative => {
  const full = path.join(templatesDir, relative);
  return {
    path: relative.split(path.sep).join('/'),
    base64Content: fs.readFileSync(full).toString('base64'),
    executable: (fs.statSync(full).mode & 0o111) !== 0,
  };
});

function sampleValues(template: Json): Json {
  const name = `${template.metadata.name.split('-').slice(-2).join('-')}`.slice(
    0,
    20,
  );
  return {
    name,
    description: `Sample ${template.metadata.title}`,
    owner: 'group:default/payments',
    system: 'system:default/checkout',
    awsRegion: 'us-east-1',
    previewAccountId: '111111111111',
    productionAccountId: '222222222222',
    alarmEmail: 'oncall@example.com',
    repoUrl: `github.com?owner=example-org&repo=${name}`,
    protectMain: true,
  };
}

type ActionSchema = {
  properties?: Record<string, ActionSchema>;
  type?: string | string[];
  enum?: unknown[];
  items?: ActionSchema;
};

/** Structural check of literal step inputs; `${{ }}` expressions are skipped. */
function inputProblems(
  value: unknown,
  schema: ActionSchema | undefined,
  at: string,
): string[] {
  if (typeof value === 'string' && value.includes('${{')) return [];
  if (!schema) return [`${at}: not in the action schema`];
  const types = ([] as string[]).concat(schema.type ?? []);
  const actual = Array.isArray(value) ? 'array' : typeof value;
  if (types.length && !types.includes(actual)) {
    return [`${at}: expected ${types.join('|')}, got ${actual}`];
  }
  if (schema.enum && !schema.enum.includes(value)) {
    return [
      `${at}: ${JSON.stringify(value)} not in ${JSON.stringify(schema.enum)}`,
    ];
  }
  if (Array.isArray(value)) {
    return value.flatMap((item, i) =>
      inputProblems(item, schema.items ?? {}, `${at}[${i}]`),
    );
  }
  if (value && typeof value === 'object' && schema.properties) {
    return Object.entries(value).flatMap(([key, child]) =>
      inputProblems(child, schema.properties?.[key], `${at}.${key}`),
    );
  }
  return [];
}

function text(files: Map<string, RenderedFile>, file: string): string {
  const found = files.get(file);
  if (!found) {
    throw new Error(
      `${file} was not rendered; got ${[...files.keys()].join(', ')}`,
    );
  }
  return Buffer.from(found.base64Content, 'base64').toString('utf8');
}

/**
 * Runs a rendered workflow step the way GitHub does (`bash -e`), with a stub
 * `gh` standing in for the pull request's current state.
 */
function runWithPullRequest(script: string, gh: string) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pr-check-'));
  try {
    const output = path.join(dir, 'output');
    fs.writeFileSync(path.join(dir, 'gh'), `#!/bin/sh\n${gh}\n`, {
      mode: 0o755,
    });
    fs.writeFileSync(output, '');
    const result = spawnSync('bash', ['-e', '-c', script], {
      env: {
        PATH: `${dir}:${process.env.PATH}`,
        GITHUB_OUTPUT: output,
        GITHUB_REPOSITORY: 'example-org/service',
        STAGE: 'pr-42',
      },
      encoding: 'utf8',
    });
    return {
      status: result.status,
      output: fs.readFileSync(output, 'utf8'),
    };
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

describe('golden-path templates', () => {
  let baseUrl: string;
  let stop: () => Promise<void>;

  beforeAll(async () => {
    const backend = await startTestBackend({
      features: [
        scaffolderPlugin,
        githubScaffolderModule,
        catalogServiceMock.factory(),
        mockServices.rootConfig.factory({
          data: {
            integrations: {
              github: [{ host: 'github.com', token: 'test-token' }],
            },
          },
        }),
      ],
    });
    const { port } = backend.server.address() as AddressInfo;
    baseUrl = `http://localhost:${port}/api/scaffolder`;
    stop = () => backend.stop();
  });

  afterAll(async () => stop?.());

  it('registers every template in the catalog location', () => {
    const location = parse(
      fs.readFileSync(path.join(templatesDir, 'all.yaml'), 'utf8'),
    );
    expect(location.kind).toBe('Location');
    expect([...location.spec.targets].sort()).toEqual(
      templateFiles().map(file => `./${file}`),
    );
  });

  it('keeps the shared parameter pages identical across templates', () => {
    const shared = (file: string) =>
      loadTemplate(file).spec.parameters.map((page: Json) => ({
        title: page.title,
        required: page.required,
        properties: page.properties,
      }));
    const [first, ...rest] = templateFiles();
    for (const file of rest) {
      expect({ file, pages: shared(file) }).toEqual({
        file,
        pages: shared(first),
      });
    }
  });

  describe.each(templateFiles())('%s', file => {
    const template = loadTemplate(file);
    const values = sampleValues(template);
    let files: Map<string, RenderedFile>;
    let log: string[];

    async function dryRun(input: Json) {
      const response = await fetch(`${baseUrl}/v2/dry-run`, {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          authorization: mockCredentials.user.header(),
        },
        body: JSON.stringify({ template, values: input, directoryContents }),
      });
      const body = await response.json();
      if (response.status !== 200) {
        throw new Error(
          `dry-run failed (${response.status}): ${JSON.stringify(body)}`,
        );
      }
      return {
        log: body.log.map((entry: Json) => String(entry.body.message)),
        files: new Map(
          (body.directoryContents as RenderedFile[]).map(entry => [
            entry.path,
            entry,
          ]),
        ) as Map<string, RenderedFile>,
      };
    }

    beforeAll(async () => {
      ({ log, files } = await dryRun(values));

      if (renderDir) {
        const out = path.join(renderDir, template.metadata.name);
        fs.rmSync(out, { recursive: true, force: true });
        for (const entry of files.values()) {
          const target = path.join(out, entry.path);
          fs.mkdirSync(path.dirname(target), { recursive: true });
          fs.writeFileSync(target, Buffer.from(entry.base64Content, 'base64'));
          if (entry.executable) fs.chmodSync(target, 0o755);
        }
      }
    });

    it('is a valid v1beta3 template', async () => {
      expect(await templateEntityV1beta3Validator.check(template as any)).toBe(
        true,
      );
      expect(template.spec.owner).toBe('group:default/platform-operators');
      expect(template.metadata.name.length).toBeLessThanOrEqual(63);
    });

    it('publishes, creates both GitHub Environments and registers the component', () => {
      const actions = template.spec.steps.map((step: Json) => step.action);
      expect(actions).toEqual(
        expect.arrayContaining([
          'publish:github',
          'github:environment:create',
          'catalog:register',
        ]),
      );
      const environments = template.spec.steps
        .filter((step: Json) => step.action === 'github:environment:create')
        .map((step: Json) => step.input.name);
      expect(environments).toEqual(['preview', 'production']);
      // Actions that cannot dry-run are skipped, never failed.
      expect(log.join('\n')).not.toMatch(/error|failed/i);
    });

    it('passes every step input the real action schemas', async () => {
      const response = await fetch(`${baseUrl}/v2/actions`, {
        headers: { authorization: mockCredentials.user.header() },
      });
      const actions: Json[] = await response.json();
      const schemas = new Map(
        actions.map(action => [action.id, action.schema]),
      );
      const problems = template.spec.steps.flatMap((step: Json) => {
        const schema = schemas.get(step.action);
        if (!schema) return [`${step.id}: unknown action ${step.action}`];
        return inputProblems(step.input ?? {}, schema.input, step.id);
      });
      expect(problems).toEqual([]);
    });

    it('renders cleanly when the optional fields are left blank', async () => {
      const { system: _s, alarmEmail: _a, ...required } = values;
      const rendered = await dryRun(required);
      const everything = [...rendered.files.keys()]
        .map(name => text(rendered.files, name))
        .join('\n');
      expect(everything).not.toMatch(/\bundefined\b|\[object Object\]/);
      expect(text(rendered.files, 'deploy/production.env')).toContain(
        'TF_VAR_alarm_email=\n',
      );
      const docs = parseAllDocuments(
        text(rendered.files, 'catalog-info.yaml'),
      ).map(d => d.toJSON());
      expect(docs.every(doc => doc.spec.system === undefined)).toBe(true);
    });

    it('renders the platform baseline', () => {
      for (const required of [
        'Makefile',
        'platform.mk',
        'catalog-info.yaml',
        'mkdocs.yml',
        'docs/index.md',
        'docs/operations.md',
        'deploy/preview.env',
        'deploy/production.env',
        'scripts/bootstrap.sh',
        'scripts/smoke.sh',
        'infra/bootstrap/main.tf',
        'infra/modules/function/main.tf',
        'infra/app/platform.tf',
        'infra/app/main.tf',
        'infra/app/outputs.tf',
        'infra/app/tests/app.tftest.hcl',
        '.github/workflows/ci.yml',
        '.github/workflows/deploy.yml',
        '.github/workflows/pr-preview.yml',
        '.github/workflows/release-stage.yml',
        '.github/actions/setup-toolchain/action.yml',
        '.github/dependabot.yml',
      ]) {
        expect(files.has(required)).toBe(true);
      }
      // Scripts are run through `bash`, so a reader that drops file modes
      // (dry-run uploads, some URL readers) cannot break them.
      expect(text(files, 'platform.mk')).toContain('bash scripts/bootstrap.sh');
      expect(text(files, 'Makefile')).toContain('bash scripts/smoke.sh');
    });

    it('leaves no scaffolder expressions behind and keeps GitHub expressions intact', () => {
      const offenders = [...files.keys()].filter(name => {
        const content = text(files, name);
        const leftover = /\$\{\{\s*(values|parameters)\./.test(content);
        const strayExpression =
          !name.startsWith('.github/') && content.includes('${{');
        return leftover || strayExpression;
      });
      expect(offenders).toEqual([]);
      expect(text(files, '.github/workflows/release-stage.yml')).toContain(
        '${{ env.DEPLOY_ROLE_ARN }}',
      );
    });

    it('writes per-account settings bound to the new repository', () => {
      const preview = text(files, 'deploy/preview.env');
      expect(preview).toContain(`SERVICE=${values.name}\n`);
      expect(preview).toContain(`REPOSITORY=example-org/${values.name}\n`);
      expect(preview).toContain('AWS_ACCOUNT_ID=111111111111\n');
      expect(preview).toContain(
        `DEPLOY_ROLE_ARN=arn:aws:iam::111111111111:role/${values.name}-preview-deploy\n`,
      );
      const production = text(files, 'deploy/production.env');
      expect(production).toContain('AWS_ACCOUNT_ID=222222222222\n');
      expect(production).toContain('TF_VAR_alarm_email=oncall@example.com\n');
      expect(production).toContain(`TF_VAR_owner=${values.owner}\n`);
    });

    it('runs one preview lifecycle at a time for each pull request', () => {
      const preview = parse(text(files, '.github/workflows/pr-preview.yml'));
      // The close event must wait for an in-flight package and deploy, and
      // must never cancel a Terraform apply half way.
      expect(preview.concurrency).toEqual({
        group: 'pr-preview-${{ github.event.pull_request.number }}',
        'cancel-in-progress': false,
      });
    });

    it('does not deploy a preview for a pull request that has closed', () => {
      const release = parse(text(files, '.github/workflows/release-stage.yml'))
        .jobs.release;
      const steps: Json[] = release.steps;
      const deploy = steps.findIndex(step => step.run === 'make deploy');
      const check = steps[deploy - 1];
      expect(check).toMatchObject({
        id: 'pr',
        if: "inputs.action == 'deploy' && startsWith(inputs.stage, 'pr-')",
        env: { GH_TOKEN: '${{ github.token }}' },
      });
      for (const step of [steps[deploy], steps[deploy + 1]]) {
        expect(step.if).toBe(
          "inputs.action == 'deploy' && steps.pr.outputs.state != 'closed'",
        );
      }

      const closed = runWithPullRequest(check.run, 'echo closed');
      expect(closed).toEqual({ status: 0, output: 'state=closed\n' });
      const open = runWithPullRequest(check.run, 'echo open');
      expect(open).toEqual({ status: 0, output: 'state=open\n' });
      // An unreadable state stops the job instead of deploying.
      expect(runWithPullRequest(check.run, 'exit 1').status).not.toBe(0);

      // GitHub refuses the workflow unless every caller grants what it asks.
      const callers = ['deploy.yml', 'pr-preview.yml'].flatMap(name =>
        Object.values<Json>(
          parse(text(files, `.github/workflows/${name}`)).jobs,
        ).filter(job => job.uses === './.github/workflows/release-stage.yml'),
      );
      expect(callers).toHaveLength(4);
      for (const job of [release, ...callers]) {
        expect(job.permissions['pull-requests']).toBe('read');
      }
    });

    it('keeps YAML valid for a description that contains YAML syntax', async () => {
      for (const description of [
        'Orders: internal API',
        'Orders "v2" # internal',
      ]) {
        const rendered = await dryRun({ ...values, description });
        const specs = rendered.files.has('openapi.yaml')
          ? ['openapi.yaml']
          : [];
        expect(
          specs.map(f => parse(text(rendered.files, f)).info.description),
        ).toEqual(specs.map(() => description));
        const [component] = parseAllDocuments(
          text(rendered.files, 'catalog-info.yaml'),
        ).map(doc => doc.toJSON());
        expect(component.metadata.description).toBe(description);
      }
    });

    it('describes the service for the catalog', () => {
      const documents = parseAllDocuments(text(files, 'catalog-info.yaml')).map(
        doc => doc.toJSON(),
      );
      const component = documents.find(doc => doc.kind === 'Component');
      expect(component.metadata.name).toBe(values.name);
      expect(component.metadata.annotations['github.com/project-slug']).toBe(
        `example-org/${values.name}`,
      );
      expect(
        component.metadata.annotations['backstage.io/source-template'],
      ).toBe(`template:default/${template.metadata.name}`);
      expect(component.spec.owner).toBe(values.owner);
      expect(component.spec.system).toBe(values.system);
      const apis = documents.filter(doc => doc.kind === 'API');
      expect(apis.map(api => api.spec.definition.$text)).toEqual(
        (component.spec.providesApis ?? []).map(() => './openapi.yaml'),
      );
      expect(component.spec.providesApis ?? []).toEqual(
        apis.map(api => api.metadata.name),
      );
      const specs = files.has('openapi.yaml') ? ['openapi.yaml'] : [];
      expect(specs.map(f => parse(text(files, f)).openapi)).toEqual(
        specs.map(() => expect.stringMatching(/^3\./)),
      );
    });
  });
});
