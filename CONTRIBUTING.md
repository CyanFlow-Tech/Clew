# 贡献指南

## 语言

- Issue、PR 描述、review 评论、代码注释、文档：用中文。
- 提交信息的 `type(scope):` 前缀用英文，冒号后的描述和正文用中文。

## 分支结构

| 分支 | 用途 | 谁能推 |
|---|---|---|
| `main` | 只放可发布的版本，每次发布打 tag | 走 PR，管理员可越过 |
| `dev` | 集成分支，当前一期的所有改动都合到这里 | 走 PR，管理员可越过 |
| `work/<名字>` | 每期一条个人分支 | 自己 |
| `<type>/<名字>/<topic>` | 功能分支，从个人分支切 | 自己 |

`dev` 和 `main` 有保护规则：必须走 PR、需要 1 个他人批准、禁止强推、禁止删除。个人分支和功能分支不加保护。

## 命名规范

**个人分支**：`work/<名字>`

```
work/kinarthur
work/qingchuan
```

一期结束删掉，下一期重建同名分支。

**功能分支**：`<type>/<名字>/<topic>`

- `type` 用 `feat` / `fix` / `perf` / `refactor` / `chore` / `docs`
- `topic` 用小写英文加连字符，2-4 个词

```
feat/kinarthur/windows-ci
fix/qingchuan/settings-path
```

**斜线代表目录层级，注意三件事**：

1. 不要建裸的 `work`、`feat`、`fix`、`perf`、`refactor`、`chore`、`docs`——一旦存在，同前缀的子分支全都建不了。
2. 不要建 `feat/<名字>` 这种中间层，功能分支要么带 topic，要么不建。
3. `dev` 和 `main` 本身是分支，所以不存在 `dev/xxx`。

## 日常流程

**开工**

```bash
git switch dev
git pull
git switch -c work/<名字>
```

**提交前同步 dev**

```bash
git fetch origin
git rebase origin/dev
```

冲突解决完 `git add` 再 `git rebase --continue`。中途想放弃用 `git rebase --abort`，回到动手之前的状态。

**推送**

```bash
git push --force-with-lease
```

rebase 之后必须强推，但只用 `--force-with-lease`，不要用 `--force`。前者在远端被改过时会拒绝推送。

**提 PR**

- 目标分支选 `dev`
- 开出来 CI 会自动跑（编译 + 打包步骤验证），不用手动触发
- 等对方批准后合并，合并方式用 merge

**合进 dev 之后**：删掉这条功能分支，个人分支留着。

## rebase 和 cherry-pick

**rebase**：把自己的提交接到另一个分支的最新位置上。

- 用在：自己的分支追 `dev`、上 PR 之前把历史理平
- 不要用在：`dev`、`main` 以及其他已经共享的分支
- 已经推过的分支 rebase 后要 `--force-with-lease`

**cherry-pick**：把某个特定提交复制到当前分支。

```bash
git switch dev
git cherry-pick <commit>
```

- 用在：只要分支上的某一个提交，其余不要
- pick 完就不要再把整条分支 merge 进来——同一个改动会二次出现，冲突和重复提交都从这里来
- 只 pick 过的分支，GitHub 会显示"未合并"，删之前自己确认改动已经在 dev 里

## 发版

一期结束、`dev` 上的内容稳定之后：

1. `dev` → PR → `main`，合并方式选 **Rebase and merge**（保持线性历史）
2. 在 `main` 上打 tag：

```bash
git switch main
git pull
git tag v0.1.0
git push origin v0.1.0
```

tag 一推，Windows 构建自动产出 artifact。

已发布的版本需要修 bug 时，从 tag 切维护分支：

```bash
git switch -c hotfix/0.1 v0.1.0
```

修完合回 `main` 打新 tag（`v0.1.1`），同时合回 `dev`。

## 提交信息

格式固定四段，正文用中文，subject 的 `type(scope):` 用英文，整行 60 字符以内：

```
fix(core): 程序根改为从可执行文件位置解析

改了什么:
1. release 构建下程序根取 exe 所在目录。
2. debug 构建仍取仓库根。

涉及文件:
- crates/clew-core/src/space.rs: 按 cfg 拆成两份实现。

影响:
- 解压到任意可写目录就能直接运行。

测试:
- cargo test -p clew-core。
```

- `type` 用 `feat` / `fix` / `perf` / `refactor` / `chore` / `docs`
- `scope` 用模块名，比如 `ui`、`scan`、`search`、`core`、`cli`
- 不写 emoji，不写 `Co-authored-by`
- 一个工作单元一个提交，改错了用 `git commit --amend` 压回原提交，不要另开一笔修正
