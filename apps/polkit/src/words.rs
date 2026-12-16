//! The dialogs' words in Simplified Chinese, by their English
//! (`denial_look::words`), as the Flutter dialog had them.

pub static CHINESE: &[(&str, &str)] = &[
    (
        "Administrator authentication required.",
        "需要管理员身份验证。",
    ),
    (
        "Authentication is required to run this command as {user}.",
        "以 {user} 身份运行此命令需要进行身份验证。",
    ),
    ("Authentication is required.", "需要进行身份验证。"),
    ("Authentication is unavailable.", "身份验证不可用。"),
    ("Authentication failed.", "身份验证失败。"),
    (
        "No account can authorize this action.",
        "没有可授权此操作的账户。",
    ),
    ("Password", "密码"),
    ("Verifying…", "正在验证…"),
    ("Preparing…", "正在准备…"),
    ("Caps Lock", "大写锁定"),
    ("Confirm", "确认"),
    ("Continue", "继续"),
    ("Close", "关闭"),
    ("Cancel", "取消"),
    ("Temporarily locked", "已暂时锁定"),
    ("Administrator", "管理员"),
    ("Allow", "允许"),
    ("Allow once", "仅允许这一次"),
    ("Always allow", "始终允许"),
    ("Decline", "拒绝"),
    ("Never allow", "始终拒绝"),
    ("Decline once", "仅拒绝这一次"),
    ("An app", "某个应用"),
    ("Open with", "打开方式"),
    ("Search apps", "搜索应用"),
    ("Always", "始终"),
    ("Just once", "仅此一次"),
    (
        "No app on this device opens this.",
        "此设备上没有可打开它的应用。",
    ),
];

pub static RUSSIAN: &[(&str, &str)] = &[
    (
        "Administrator authentication required.",
        "Требуется аутентификация администратора.",
    ),
    (
        "Authentication is required to run this command as {user}.",
        "Для запуска этой команды от имени {user} требуется аутентификация.",
    ),
    ("Authentication is required.", "Требуется аутентификация."),
    (
        "Authentication is unavailable.",
        "Аутентификация недоступна.",
    ),
    ("Authentication failed.", "Ошибка аутентификации."),
    (
        "No account can authorize this action.",
        "Нет учётной записи, которая может разрешить это действие.",
    ),
    ("Password", "Пароль"),
    ("Verifying…", "Проверка…"),
    ("Preparing…", "Подготовка…"),
    ("Caps Lock", "Caps Lock"),
    ("Confirm", "Подтвердить"),
    ("Continue", "Продолжить"),
    ("Close", "Закрыть"),
    ("Cancel", "Отмена"),
    ("Temporarily locked", "Временно заблокировано"),
    ("Administrator", "Администратор"),
    ("Allow", "Разрешить"),
    ("Allow once", "Разрешить один раз"),
    ("Always allow", "Всегда разрешать"),
    ("Decline", "Отклонить"),
    ("Never allow", "Никогда не разрешать"),
    ("Decline once", "Отклонить один раз"),
    ("An app", "Приложение"),
    ("Open with", "Открыть с помощью"),
    ("Search apps", "Поиск приложений"),
    ("Always", "Всегда"),
    ("Just once", "Только один раз"),
    (
        "No app on this device opens this.",
        "На этом устройстве нет приложений для открытия.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn russian_table_is_sound_and_complete() {
        assert_eq!(
            denial_look::words::faults(super::RUSSIAN),
            Vec::<String>::new()
        );
        let ru: std::collections::HashSet<&str> = super::RUSSIAN.iter().map(|(k, _)| *k).collect();
        let missing: Vec<&str> = super::CHINESE
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| !ru.contains(k))
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
    }
}
