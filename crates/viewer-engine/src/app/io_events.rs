//! Xử lý kết quả trả về từ server / luồng nền (IoEvent).

use super::*;

impl ViewerApp {
    pub(super) fn handle_io(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.io_rx.try_recv() {
            match ev {
                IoEvent::FileOpened { name, bytes, remote, add, folder, geo_missing } => {
                    self.server.busy = false;
                    if let Some(key) = &remote {
                        self.downloads = self.downloads.saturating_sub(1);
                        self.server.status.clear();
                        self.keep_remote_copy(key, &bytes);
                    }
                    let p = PendingLoad { name, bytes: Arc::new(bytes), remote, add, folder, cached: None, geo_missing };
                    self.enqueue(p, ctx);
                }
                IoEvent::GeometryOpened { name, bytes, size, remote, add, folder } => {
                    self.server.busy = false;
                    self.downloads = self.downloads.saturating_sub(1);
                    self.server.status.clear();
                    let p = PendingLoad { name, bytes: Arc::new(bytes), remote: Some(remote), add, folder, cached: Some(size), geo_missing: false };
                    self.enqueue(p, ctx);
                }
                IoEvent::UploadPicked { name, bytes, folder } => {
                    let folder = folder.or(self.dir.active_folder);
                    if !self.dir.can_edit_in(folder) {
                        self.notify(trf!("Không có quyền Sửa trong thư mục \"{}\": chưa thêm {name}", self.dir.folder_name(folder); name = name), true);
                        continue;
                    }
                    let path = join_remote(&self.server.upload_dir, &name);
                    if self.server.offline {
                        // Không có mạng: giữ trong kho, tải lên NAS khi kết nối lại.
                        let s = &self.server.settings;
                        let project = s.accounts.then_some(s.project);
                        if self.store.put_remote(&s.base_url, project, &path, &bytes, None, true) {
                            let remote = crate::io::remote_key(s, &path);
                            self.notify(trf!("Không có mạng: {path} được giữ trong máy và sẽ tải lên server khi kết nối lại"; path = path), false);
                            self.open_bytes(name, bytes, Some(remote), true, folder, ctx);
                            self.files_from_store();
                        } else {
                            self.notify(tr("Không lưu được file vào thư mục dữ liệu trong máy"), true);
                        }
                        continue;
                    }
                    // Import: vừa tải lên NAS vừa mở luôn trong khung xem.
                    let remote = crate::io::remote_key(&self.server.settings, &path);
                    self.open_bytes(name, bytes.clone(), Some(remote), true, folder, ctx);
                    self.start_upload(path, bytes, folder);
                }
                IoEvent::ServerInfo(r) => match r {
                    Ok(info) => {
                        self.server.info_checked = true;
                        self.server.offline = false;
                        self.server.status = trf!("Đã kết nối {} v{}", info.name, info.version);
                        self.server.settings.accounts = info.accounts;
                        let accounts = info.accounts;
                        self.server.info = Some(info);
                        if accounts {
                            self.io.fetch_me(&self.server.settings);
                        } else {
                            self.server.me = None;
                            self.switch_layout("local".into());
                            self.refresh_files();
                            self.open_pending();
                        }
                    }
                    Err(e) => {
                        self.server.info_checked = true;
                        self.server.busy = false;
                        self.server.info = None;
                        self.server.status = trf!("Không kết nối được: {e}"; e = e);
                        self.go_offline();
                    }
                },
                IoEvent::Upgrade(r) => match r {
                    Ok(link) => {
                        self.egui_ctx.open_url(egui::OpenUrl::new_tab(link.url));
                        self.notify(tr("Đã mở trang thanh toán trong trình duyệt. Thanh toán xong, bấm Làm mới."), false);
                    }
                    Err(e) => self.notify(trf!("Nâng cấp Pro: {e}"; e = e), true),
                },
                IoEvent::LoggedIn(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(login) => {
                            // Bản web dùng cookie HttpOnly; bản desktop giữ mã phiên để gửi kèm.
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                self.server.settings.token = login.token.clone();
                            }
                            self.server.login_password.clear();
                            self.server.login_error.clear();
                            self.notify(trf!("Xin chào {}", login.me.user.display_name), false);
                            if login.me.user.is_admin {
                                self.io.admin_teams(&self.server.settings);
                            }
                            self.server.me = Some(login.me);
                            self.server.me_checked = true;
                            // Có link mở thẳng file thì vào viewer ngay, không qua danh sách dự án.
                            self.server.in_project = self.server.pending_open.is_some();
                            self.io.fetch_projects(&self.server.settings);
                            self.refresh_files();
                            self.open_pending();
                        }
                        Err(e) => {
                            self.server.login_error =
                                e.split_once(": ").map(|(_, m)| m.to_owned()).unwrap_or(e);
                        }
                    }
                }
                IoEvent::Me(r) => {
                    self.server.busy = false;
                    self.server.me_checked = true;
                    match r {
                        Ok(me) => {
                            let first = self.server.me.is_none();
                            if me.user.is_admin && first {
                                self.io.admin_teams(&self.server.settings);
                            }
                            if self.server.pending_open.is_some() {
                                self.server.in_project = true;
                            }
                            if let Some(sc) = &me.share {
                                // Link chia sẻ: chỉ có một dự án, mở luôn.
                                self.server.settings.project = sc.project;
                            }
                            self.server.me = Some(me);
                            self.io.fetch_projects(&self.server.settings);
                            self.refresh_files();
                            self.open_pending();
                        }
                        Err(_) => self.logged_out(),
                    }
                }
                IoEvent::MeUpdated(r) => match r {
                    Ok(me) => {
                        self.account.name = me.user.display_name.clone();
                        self.notify(trf!("Đã đổi tên hiển thị thành {}", me.user.display_name), false);
                        self.server.me = Some(me);
                    }
                    Err(e) => self.notify(trf!("Không đổi được tên: {e}"; e = e), true),
                },
                IoEvent::Projects(r) => match r {
                    Ok(list) => {
                        self.server.projects = list.projects;
                        if let Some(me) = &self.server.me {
                            // Nhớ để mở được khi offline; dự án đã mất quyền thì xoá bản trong máy.
                            self.store.save_account(&self.server.settings.base_url, me, &self.server.projects);
                        }
                        // Tải lại thành viên dự án (người đăng nhập hoặc quyền có thể đã đổi).
                        self.server.members.loaded_for = 0;
                        // Dự án đã chọn không còn (bị xoá / mất quyền): về "Chung".
                        if !self.server.projects.iter().any(|p| p.id == self.server.settings.project) {
                            self.select_project(api_types::COMMON_PROJECT);
                        }
                        // Tuỳ chỉnh: đăng nhập xong mở lại dự án lần trước.
                        if !self.server.auto_opened && self.server.me.is_some() {
                            self.server.auto_opened = true;
                            let id = self.server.settings.project;
                            if self.server.is_guest() && !self.server.in_project {
                                self.open_project(id);
                            } else if (self.server.url_project || self.prefs.reopen_last_project)
                                && !self.server.in_project
                                && id != api_types::COMMON_PROJECT
                            {
                                self.open_project(id);
                            }
                        }
                    }
                    Err(e) => self.notify(trf!("Lỗi tải danh sách dự án: {e}"; e = e), true),
                },
                IoEvent::ProjectCreated(r) => match r {
                    Ok(p) => {
                        self.notify(trf!("Đã tạo dự án {}", p.name), false);
                        self.server.new_project.clear();
                        if let Some(me) = &mut self.server.me {
                            me.plan.used_projects += 1;
                        }
                        let id = p.id;
                        self.server.projects.push(p);
                        self.open_project(id);
                        self.io.fetch_projects(&self.server.settings);
                    }
                    Err(e) => self.notify(trf!("Không tạo được dự án: {e}"; e = e), true),
                },
                IoEvent::Done { what, result } => {
                    self.server.busy = false;
                    match (what, result) {
                        (Action::Logout, _) => {
                            self.store.forget_account(&self.server.settings.base_url);
                            self.logged_out();
                            self.notify(tr("Đã đăng xuất"), false);
                        }
                        (Action::DeleteFile(p), Ok(())) => {
                            self.notify(trf!("Đã xoá {p} trên server"; p = p), false);
                            self.refresh_files();
                        }
                        (Action::DeleteProject(_), Ok(())) => {
                            self.notify(tr("Đã xoá dự án"), false);
                            if !self.dir.files.is_empty() {
                                let all = self.dir.files.iter().map(|f| f.id).collect();
                                self.dir_actions.push(DirAction::Delete(all));
                            }
                            self.server.settings.project = api_types::COMMON_PROJECT;
                            self.server.files.clear();
                            self.back_to_projects();
                        }
                        (Action::ChangePassword, Ok(())) => {
                            self.account.clear_passwords();
                            self.notify(tr("Đã đổi mật khẩu"), false);
                        }
                        (Action::LogoutOthers, Ok(())) => self.notify(tr("Đã đăng xuất các thiết bị khác"), false),
                        (Action::ProjectImage, Ok(())) => {
                            self.notify(tr("Đã đặt ảnh dự án"), false);
                            self.io.fetch_projects(&self.server.settings);
                        }
                        (Action::ProjectImageRemoved, Ok(())) => {
                            self.notify(tr("Đã bỏ ảnh dự án"), false);
                            self.io.fetch_projects(&self.server.settings);
                        }
                        (Action::RenameProject(id, name), Ok(())) => {
                            if let Some(p) = self.server.projects.iter_mut().find(|p| p.id == id) {
                                p.name = name.clone();
                            }
                            self.notify(trf!("Đã đổi tên dự án thành {}", name), false);
                            self.io.fetch_projects(&self.server.settings);
                        }
                        (Action::Team(msg), Ok(())) => {
                            self.notify(msg, false);
                            self.io.fetch_me(&self.server.settings);
                            self.io.people(&self.server.settings);
                        }
                        (Action::Admin(msg), Ok(())) => {
                            self.notify(msg, false);
                            self.io.admin_teams(&self.server.settings);
                            self.io.admin_companies(&self.server.settings);
                            self.io.fetch_me(&self.server.settings);
                        }
                        (_, Err(e)) => self.notify(e, true),
                    }
                }
                IoEvent::AdminUsers(r) => match r {
                    Ok(l) => self.server.admin.users = l.users,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::AdminTeams(r) => match r {
                    Ok(l) => self.server.admin.teams = l.teams,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Members(project, r) => match r {
                    Ok(l) if project == self.server.members.project => self.server.members.members = l.members,
                    Ok(_) => {}
                    Err(e) => self.notify(e, true),
                },
                IoEvent::FolderGrants(project, r) => match r {
                    Ok(g) if project == self.folder_access.project => {
                        self.folder_access.grants = g.grants;
                        self.folder_access.loaded = true;
                    }
                    Ok(_) => {}
                    Err(e) => self.notify(trf!("Quyền thư mục: {e}"; e = e), true),
                },
                IoEvent::People(r) => match r {
                    Ok(p) => self.server.members.people = p,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Lookup(project, r) => match r {
                    Ok(p) if project == self.server.members.project => {
                        let st = &mut self.server.members;
                        if !st.people.users.iter().any(|u| u.id == p.id) {
                            st.people.users.push(p.clone());
                        }
                        st.pick = Some(crate::members::Pick::User(p.id));
                        st.invite.clear();
                    }
                    Ok(_) => {}
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Companies(r) => match r {
                    Ok(l) => self.server.admin.companies = l.companies,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Company(r) => match r {
                    Ok(d) => {
                        if self.server.company.open == Some(d.company.id) {
                            self.server.company.detail = Some(d);
                        }
                        // Licence / quyền quản trị của chính mình có thể vừa đổi.
                        self.io.fetch_me(&self.server.settings);
                        if self.server.admin.open {
                            self.io.admin_companies(&self.server.settings);
                            self.io.admin_users(&self.server.settings);
                        }
                    }
                    Err(e) => self.notify(e, true),
                },
                IoEvent::AdminUser(r) => match r {
                    Ok(u) => {
                        self.notify(trf!("Đã lưu tài khoản {}", u.username), false);
                        self.server.admin.new_user = Default::default();
                        self.io.admin_users(&self.server.settings);
                    }
                    Err(e) => self.notify(e, true),
                },
                IoEvent::FileList(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(list) => {
                            // File của dự án hiện thẳng trong tab Directory (chưa nạp).
                            let s = &self.server.settings;
                            let listed: Vec<(String, String, usize)> =
                                list.files.iter().map(|f| (crate::io::remote_key(s, &f.path), f.name.clone(), f.size as usize)).collect();
                            let (accounts, project) = (s.accounts, s.project);
                            self.dir.sync_remote(&listed, |k| {
                                let p = crate::io::split_remote(k).0;
                                if accounts { p == Some(project) } else { p.is_none() }
                            });
                            self.server.files = list.files;
                            self.sync_store();
                            self.start_restore();
                            if self.server.status.starts_with(tr("Lỗi liệt kê file: {e}").split('{').next().unwrap_or("-")) {
                                self.server.status.clear();
                            }
                        }
                        Err(e) => {
                            if crate::store::is_network_error(&e) && self.go_offline() {
                                continue;
                            }
                            if e.starts_with("HTTP 401") && self.server.settings.accounts {
                                self.logged_out();
                            }
                            if e.starts_with("HTTP 404") && self.server.settings.accounts {
                                // Dự án nhớ từ lần trước đã bị xoá hoặc không còn quyền vào: bỏ qua.
                                self.server.settings.project = 0;
                                self.server.files.clear();
                                continue;
                            }
                            self.server.status = trf!("Lỗi liệt kê file: {e}"; e = e);
                        }
                    }
                }
                IoEvent::Uploaded(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(u) => {
                            self.notify(trf!("Đã tải lên server: {}", u.file.path), false);
                            {
                                let s = &self.server.settings;
                                self.store.mark_uploaded(&s.base_url, s.accounts.then_some(s.project), &u.file);
                            }
                            if let Some(f) = self.dir.files.iter_mut().find(|f| f.name == u.file.name && f.remote.is_none()) {
                                f.remote = Some(crate::io::remote_key(&self.server.settings, &u.file.path));
                                f.bytes = None;
                            }
                            self.io.fetch_list(&self.server.settings);
                        }
                        Err(e) => self.notify(trf!("Upload lỗi: {e}"; e = e), true),
                    }
                }
                IoEvent::Cached { key, result } => {
                    self.cache_busy = false;
                    match result {
                        Ok(bytes) => self.keep_remote_copy(&key, &bytes),
                        Err(e) => {
                            if crate::store::is_network_error(&e) {
                                self.cache_queue.clear();
                            }
                            log::warn!("không tải được {key} về máy: {e}");
                        }
                    }
                    self.pump_cache();
                }
                IoEvent::Versions { key, result } => {
                    if let Some(h) = self.history.as_mut().filter(|h| h.key == key) {
                        h.list = Some(result.map(|l| l.versions));
                    }
                }
                IoEvent::VersionRestored { key, result } => match result {
                    Ok(u) => {
                        self.notify(trf!("Đã khôi phục bản cũ: {}", u.file.name), false);
                        // Nạp lại file (nếu đang nạp) để thấy bản vừa khôi phục; tải lại lịch sử.
                        if let Some(f) = self.dir.files.iter().find(|f| f.remote.as_deref() == Some(key.as_str())) {
                            if f.part.is_some() {
                                self.dir_actions.push(crate::directory::DirAction::Unload(f.id));
                                self.dir_actions.push(crate::directory::DirAction::Reload(f.id));
                            }
                        }
                        let (settings, path) = self.server.settings.for_remote(&key);
                        self.io.fetch_versions(&settings, path);
                        self.io.fetch_list(&self.server.settings);
                        if let Some(h) = self.history.as_mut().filter(|h| h.key == key) {
                            h.busy = false;
                            h.list = None;
                        }
                    }
                    Err(e) => {
                        if let Some(h) = self.history.as_mut() {
                            h.busy = false;
                        }
                        self.notify(trf!("Khôi phục lỗi: {e}"; e = e), true);
                    }
                },
                IoEvent::SharedItems(p, r) => self.on_shared_items(p, r),
                IoEvent::SharedCreated { project, local, result } => self.on_shared_created(project, local, result),
                IoEvent::SharedUpdated(p, r) => self.on_shared_updated(p, r),
                IoEvent::SharedLayout(p, r) => self.on_shared_layout(p, r),
                IoEvent::ProjectImage { id, updated, result } => {
                    let tex = result.ok().and_then(|b| decode_png(&b).ok()).map(|img| {
                        ctx.load_texture(format!("project-image-{id}-{updated}"), img, egui::TextureOptions::LINEAR)
                    });
                    self.server.project_images.insert(id, (updated, tex));
                }
                IoEvent::Erection(p, r) => self.on_erection(p, r),
                IoEvent::Photos(p, r) => self.on_photos(p, r),
                IoEvent::Photo { project, id, thumb, result } => self.on_photo(ctx, project, id, thumb, result),
                IoEvent::PhotoUploaded(p, r) => self.on_photo_uploaded(p, r),
                IoEvent::ProjectDash(p, r) => self.on_project_dash(p, r),
                IoEvent::DashLinks(c, r) => match r {
                    Ok(l) => self.photos.links = Some((c, l.links)),
                    Err(e) => self.notify(trf!("Lỗi tải link dashboard: {e}"; e = e), true),
                },
                IoEvent::Shares(p, r) => match r {
                    Ok(l) => self.site.shares = Some((p, l.links)),
                    Err(e) => self.notify(trf!("Lỗi tải link chia sẻ: {e}"; e = e), true),
                },
                IoEvent::Tokens(r, created) => match r {
                    Ok(l) => {
                        self.site.tokens = Some(l.tokens);
                        if created.is_some() {
                            self.site.created_token = created;
                        }
                    }
                    Err(e) => self.notify(trf!("Lỗi tải token API: {e}"; e = e), true),
                },
                IoEvent::DataIndex(p, r) => match r {
                    Ok(ix) => self.site.data_index = Some((p, ix.tables)),
                    Err(e) => log::warn!("không tải được danh sách bảng dữ liệu: {e}"),
                },
                IoEvent::DataUploaded { key, result } => self.on_data_uploaded(key, result),
                IoEvent::Error(e) => {
                    self.server.busy = false;
                    self.pending_compare = None;
                    self.notify(e, true);
                }
                IoEvent::DownloadFailed(e) => {
                    self.downloads = self.downloads.saturating_sub(1);
                    self.server.busy = self.downloads > 0;
                    self.pending_compare = None;
                    self.notify(e, true);
                }
            }
        }
    }
}
